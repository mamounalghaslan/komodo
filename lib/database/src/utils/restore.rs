use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow};
use async_compression::tokio::bufread::GzipDecoder;
use futures_util::{
  StreamExt, TryStreamExt, stream::FuturesUnordered,
};
use mungos::{
  bulk_update::{BulkUpdate, bulk_update_retry_too_big},
  mongodb::{
    Database,
    bson::{Document, doc},
  },
};
use tokio::io::BufReader;
use tokio_util::codec::{FramedRead, LinesCodec};
use tracing::{error, info, warn};

use super::{
  bulk::check_bulk_write_result,
  folders::{BackupFolder, backup_folders, read_skipped},
};

/// What a restore brought back.
pub struct RestoredBackup {
  pub folder: BackupFolder,
  /// Whether it finished, and has everything the database had.
  pub whole: bool,
  /// What the backup has but couldn't be read or written, a line for
  /// each problem of a collection. The caller must not call the
  /// restore a success without saying so.
  pub missing: Vec<String>,
}

/// Restores a backup into `db`, which has to be empty: a restore
/// upserts by `_id`, so into a database with data it would leave the
/// newer documents mixed in with the old ones. The backup is the one
/// in `folder` (relative to `backups_folder`, or absolute), or the
/// newest complete one.
pub async fn restore_into_empty(
  db: &Database,
  backups_folder: &Path,
  folder: Option<&Path>,
) -> anyhow::Result<RestoredBackup> {
  refuse_non_empty(db).await?;
  let picked = pick_restore_folder(backups_folder, folder).await?;
  if !picked.complete {
    let why = if picked.failed() {
      "is a failed backup: it was stopped part way, so it holds only some of the collections"
    } else {
      "isn't marked complete: it was made before v2.4, which didn't mark backups complete"
    };
    warn!("{:?} {why}", picked.path);
  }
  let skipped = read_skipped(&picked.path).await;
  let whole = picked.complete && matches!(skipped, Ok(None));
  match skipped {
    Ok(Some(skipped)) => warn!(
      "{:?} doesn't have everything the database had when it was made. What is missing isn't restored\n{skipped}",
      picked.path
    ),
    Ok(None) => {}
    Err(e) => warn!("{e:#}"),
  }
  let missing = restore(db, backups_folder, &picked.path).await?;
  Ok(RestoredBackup {
    folder: picked,
    whole,
    missing,
  })
}

async fn refuse_non_empty(db: &Database) -> anyhow::Result<()> {
  let collections = db
    .list_collection_names()
    .await
    .context("Failed to list collections on target db")?;
  for collection in collections {
    // The database's own, not data of Komodo's.
    if collection.starts_with("system.") {
      continue;
    }
    let document = db
      .collection::<Document>(&collection)
      .find_one(Document::new())
      .await
      .with_context(|| {
        format!("Failed to read {collection} on target db")
      })?;
    if document.is_some() {
      return Err(anyhow!(
        "Database '{}' is not empty: '{collection}' holds documents. \
        A restore only writes into an empty database, give it a new name",
        db.name()
      ));
    }
  }
  Ok(())
}

/// The backup folder a restore reads, the one place it is picked:
/// `restore_folder` when given (relative to `backups_folder`, or
/// absolute), complete or not, otherwise the newest complete backup
/// ([COMPLETE_MARKER](super::COMPLETE_MARKER)). A failed backup
/// leaves a dated folder with only some collections: picked as "the
/// latest", it restored a partial database.
///
/// An incomplete folder given on purpose is restored all the same
/// ([BackupFolder::complete] false), with a warning.
async fn pick_restore_folder(
  backups_folder: &Path,
  restore_folder: Option<&Path>,
) -> anyhow::Result<BackupFolder> {
  let Some(restore_folder) = restore_folder else {
    return latest_restore_folder(backups_folder).await;
  };
  let path = backups_folder
    .join(restore_folder)
    .components()
    .collect::<PathBuf>();
  Ok(BackupFolder::read(path).await)
}

/// Restores the backup in `restore_folder`, the folder
/// [pick_restore_folder] picked (its `path`), and its Stats. Gives
/// what is missing ([RestoredBackup::missing]).
async fn restore(
  db: &Database,
  backups_folder: &Path,
  restore_folder: &Path,
) -> anyhow::Result<Vec<String>> {
  info!("Restore folder: {restore_folder:?}");

  let restore_files =
    get_restore_files(backups_folder, restore_folder).await?;

  let mut handles = restore_files
    .into_iter()
    .map(|(collection, restore_file)| {
      let db = db.clone();
      async {
        let col = collection.clone();
        tokio::join!(
          async { col },
          tokio::spawn(async move {
            restore_collection(&db, &collection, &restore_file).await
          })
        )
      }
    })
    .collect::<FuturesUnordered<_>>();

  let mut missing = Vec::new();
  while let Some((collection, res)) = handles.next().await {
    let problems = res.unwrap_or_else(|e| {
      error!("[{collection}]: {e:#}");
      vec![format!("The restore of it failed: {e:#}")]
    });
    missing.extend(
      problems
        .into_iter()
        .map(|problem| format!("[{collection}]: {problem}")),
    );
  }
  missing.sort();

  if missing.is_empty() {
    info!("Finished restoring database ✅");
  } else {
    error!("Finished restoring database with errors 🚨");
  }
  Ok(missing)
}

/// Restores what it can of a collection. Gives what is missing then.
async fn restore_collection(
  db: &Database,
  collection: &str,
  restore_file: &Path,
) -> Vec<String> {
  let file = match tokio::fs::File::open(restore_file).await {
    Ok(file) => file,
    Err(e) => {
      error!("[{collection}]: Failed to open {restore_file:?} | {e}");
      return vec![format!("Failed to open {restore_file:?}: {e}")];
    }
  };
  let mut reader = FramedRead::new(
    GzipDecoder::new(BufReader::new(file)),
    LinesCodec::new(),
  );

  let mut batch = Batch::default();
  let mut count = 0;
  let mut line_number = 0;
  let mut lines = Problems::default();
  let mut writes = Problems::default();
  // A batch is one ordered command: after the first document which
  // fails, none of the rest is written.
  let mut in_failed_batches = 0;
  let mut stopped = None;
  loop {
    let line = match reader.try_next().await {
      Ok(Some(line)) => line,
      Ok(None) => break,
      Err(e) => {
        error!(
          "[{collection}]: Failed to read the backup after line {line_number} | {e}"
        );
        stopped = Some(format!(
          "Everything after line {line_number} of the backup, which can't be read: {e}"
        ));
        break;
      }
    };
    line_number += 1;
    if line.is_empty() {
      continue;
    }
    let upsert = match upsert_of_line(&line) {
      Ok(upsert) => upsert,
      Err(why) => {
        error!(
          "[{collection}]: Line {line_number} of the backup isn't restored: {why}"
        );
        lines.add(format!("line {line_number}: {why}"));
        continue;
      }
    };
    count += 1;
    if let Some(full) = batch.add(upsert, line.len())
      && let Err(e) = full.write(db, collection).await
    {
      error!("[{collection}]: {e:#}");
      writes.add(format!("{e:#}"));
      in_failed_batches += full.upserts.len();
    }
  }
  if !batch.upserts.is_empty()
    && let Err(e) = batch.write(db, collection).await
  {
    error!("[{collection}]: {e:#}");
    writes.add(format!("{e:#}"));
    in_failed_batches += batch.upserts.len();
  }
  if count > 0 && writes.count == 0 {
    info!("[{collection}]: Restored {count} items");
  }

  let mut missing = Vec::new();
  if lines.count > 0 {
    missing.push(format!(
      "{} line{} of the backup, the first one is {}",
      lines.count,
      if lines.count == 1 { "" } else { "s" },
      lines.first
    ));
  }
  if writes.count > 0 {
    missing.push(format!(
      "Documents which couldn't be written, some or all of the {in_failed_batches} in the batches which failed. The first error is: {}",
      writes.first
    ));
  }
  missing.extend(stopped);
  missing
}

/// How often something went wrong, and how at first: a damaged file
/// can have thousands of such lines.
#[derive(Default)]
struct Problems {
  count: usize,
  first: String,
}

impl Problems {
  fn add(&mut self, problem: String) {
    if self.count == 0 {
      self.first = problem;
    }
    self.count += 1;
  }
}

/// The newest complete backup folder (see
/// [COMPLETE_MARKER](super::COMPLETE_MARKER)), for
/// [pick_restore_folder]. Without one, nothing is picked: the error
/// names the folder to pass ([no_complete_backup]).
async fn latest_restore_folder(
  backups_folder: &Path,
) -> anyhow::Result<BackupFolder> {
  let folders = backup_folders(backups_folder).await?;
  if let Some(latest) = folders.iter().rev().find(|f| f.complete) {
    return Ok(latest.clone());
  }
  Err(no_complete_backup(backups_folder, &folders))
}

/// Why no backup in `backups_folder` is restored by default, given
/// its dated `folders` (oldest first, none complete), and which one
/// to pass with `--folder`: the newest made before v2.4
/// (neither marker: it finished as far as anyone can tell) when there
/// is one, even when failed backups (the STARTED marker alone, only
/// some of the collections) are newer, as after a run of failed
/// nightly backups right after the upgrade. Otherwise the newest
/// failed one, said to be failed.
fn no_complete_backup(
  backups_folder: &Path,
  folders: &[BackupFolder],
) -> anyhow::Error {
  let name = |folder: &BackupFolder| {
    folder
      .path
      .file_name()
      .unwrap_or_default()
      .to_string_lossy()
      .to_string()
  };
  let Some(newest) = folders.last() else {
    return anyhow!("No backup folders found in {backups_folder:?}");
  };
  if let Some(unmarked) =
    folders.iter().rev().find(|folder| !folder.started)
  {
    let unmarked = name(unmarked);
    let newer_failed = if newest.failed() {
      format!(
        " The newer backup '{}' failed part way (it holds only some of the collections).",
        name(newest)
      )
    } else {
      String::new()
    };
    return anyhow!(
      "No backup in {backups_folder:?} is marked complete.{newer_failed} The newest backup made before v2.4, \
      which didn't mark backups complete, is '{unmarked}'. Pass `--folder {unmarked}` to restore it"
    );
  }
  let failed = name(newest);
  anyhow!(
    "No backup in {backups_folder:?} is complete: the newest, '{failed}', failed or was stopped part way, \
    so it holds only some of the collections. Pass `--folder {failed}` to restore it anyway"
  )
}

/// The documents which are written together.
#[derive(Default)]
struct Batch {
  upserts: Vec<BulkUpdate>,
  /// What the documents take in the backup, about as much as in
  /// memory.
  bytes: usize,
}

impl Batch {
  const MAX_DOCUMENTS: usize = 10_000;
  /// Some collections (Update, DiskScan) have documents of megabytes,
  /// and MongoDB 7 refuses a write over 16 MB. Such a write is sent
  /// again in halves, but a half which is still too large is lost. So
  /// a batch stays well below that, unless it is one document.
  const MAX_BYTES: usize = 8 * 1024 * 1024;

  /// Gives the documents before this one, to be written now, when
  /// there is no room for it with them.
  #[must_use]
  fn add(
    &mut self,
    upsert: BulkUpdate,
    bytes: usize,
  ) -> Option<Batch> {
    let full = !self.upserts.is_empty()
      && (self.upserts.len() >= Self::MAX_DOCUMENTS
        || self.bytes + bytes > Self::MAX_BYTES);
    let before = full.then(|| std::mem::take(self));
    self.upserts.push(upsert);
    self.bytes += bytes;
    before
  }

  async fn write(
    &self,
    db: &Database,
    collection: &str,
  ) -> anyhow::Result<()> {
    bulk_update_retry_too_big(db, collection, &self.upserts, true)
      .await
      .and_then(|res| check_bulk_write_result(&res))
      .context("Failed to flush documents")
  }
}

/// The upsert of a line of a backup, or why there is none: without
/// the content, which can be a secret. The errors of serde quote it.
fn upsert_of_line(line: &str) -> Result<BulkUpdate, String> {
  let document =
    serde_json::from_str::<Document>(line).map_err(|e| {
      format!(
        "it can't be read ({:?} error in column {})",
        e.classify(),
        e.column()
      )
    })?;
  upsert_by_id(document)
    .ok_or_else(|| String::from("its document has no _id"))
}

/// The upsert of a backed up / copied document by its `_id`, whatever
/// its type: an ObjectId for most, a string for some (the organization
/// branding is `_id: "branding"`), which were skipped before. None
/// without an `_id`.
pub(crate) fn upsert_by_id(document: Document) -> Option<BulkUpdate> {
  let id = document.get("_id")?.clone();
  Some(BulkUpdate {
    query: doc! { "_id": id },
    update: doc! { "$set": document },
  })
}

async fn get_restore_files(
  backups_folder: &Path,
  restore_folder: &Path,
) -> anyhow::Result<Vec<(String, PathBuf)>> {
  let mut restore_dir =
    tokio::fs::read_dir(restore_folder).await.with_context(|| {
      format!("Failed to read restore directory {restore_folder:?}")
    })?;

  let mut restore_files: Vec<(String, PathBuf)> = Vec::new();

  // Stats are backed up outside the dated folders, and only
  // exist if the source database had a Stats collection. A folder
  // holding its own copy is restored with that one only.
  let stats_path: PathBuf =
    backups_folder.join("Stats.gz").components().collect();
  if tokio::fs::try_exists(restore_folder.join("Stats.gz"))
    .await
    .unwrap_or(false)
  {
    // Read with the folder's other files below.
  } else if tokio::fs::try_exists(&stats_path).await.unwrap_or(false)
  {
    restore_files.push((String::from("Stats"), stats_path));
  } else {
    info!(
      "No Stats.gz found in backups folder, skipping Stats restore"
    );
  }

  loop {
    match restore_dir
      .next_entry()
      .await
      .context("Failed to read restore dir entry")
    {
      Ok(Some(file)) => {
        let path = file.path();
        let Some(file_name) = path.file_name() else {
          continue;
        };
        let Some(file_name) = file_name.to_str() else {
          continue;
        };
        let Some(collection) = file_name.strip_suffix(".gz") else {
          continue;
        };
        restore_files.push((
          collection.to_string(),
          path.components().collect(),
        ));
      }
      Ok(None) => break,
      Err(e) => {
        // A persistent read_dir error cannot make progress,
        // break instead of looping forever.
        warn!("{e:#}");
        break;
      }
    }
  }

  // The shared Stats alone, or nothing, is not the backup asked for.
  if restore_files
    .iter()
    .all(|(collection, _)| collection == "Stats")
  {
    return Err(anyhow!(
      "{restore_folder:?} holds no backup: there are no collection files in it"
    ));
  }

  Ok(restore_files)
}

#[cfg(test)]
mod tests {
  use mungos::mongodb::bson::{Bson, oid::ObjectId};

  use super::*;

  /// Documents are upserted by their `_id` whatever its type (the
  /// organization branding is `_id: "branding"`).
  #[test]
  fn documents_are_upserted_by_any_id() {
    let oid = ObjectId::new();
    let ids: [Bson; 3] = [oid.into(), "branding".into(), 7.into()];
    for id in ids {
      let document = doc! { "_id": id.clone(), "name": "document" };
      let upsert = upsert_by_id(document.clone()).unwrap();
      assert_eq!(upsert.query, doc! { "_id": id });
      assert_eq!(upsert.update, doc! { "$set": document });
    }
    assert!(upsert_by_id(doc! { "name": "no id" }).is_none());
  }

  #[test]
  fn the_error_of_a_line_does_not_quote_it() {
    for (line, says) in [
      (
        r#"{ "_id": "a", "password": "hunter2"#,
        "Eof error in column",
      ),
      (r#"{ "_id": "a" "hunter2" }"#, "Syntax error in column"),
      (r#""hunter2""#, "Data error in column"),
      (
        r#"{ "_id": { "$oid": "hunter2" } }"#,
        "Data error in column",
      ),
      (r#"{ "password": "hunter2" }"#, "no _id"),
    ] {
      let why = upsert_of_line(line).err().expect(line);
      assert!(why.contains(says), "{line}: {why}");
      assert!(!why.contains("hunter2"), "{why}");
    }
  }

  /// The stats are full of them.
  #[test]
  fn decimals_come_back_as_they_were() {
    let values = (1..2000).map(|n| 100.0 / f64::from(n)).chain([
      2.1479110717773438,
      1.0,
      f64::MIN_POSITIVE,
      f64::MAX,
    ]);
    for value in values {
      let line = serde_json::to_string(&doc! { "value": value });
      let restored: Document =
        serde_json::from_str(&line.unwrap()).unwrap();
      assert_eq!(restored, doc! { "value": value });
    }
  }

  /// The disk scans of a year can be gigabytes.
  #[test]
  fn a_batch_is_full_by_number_or_by_size() {
    let batches = |sizes: &[usize]| {
      let mut batch = Batch::default();
      let mut written = Vec::new();
      for bytes in sizes {
        let upsert = upsert_by_id(doc! { "_id": 1 }).unwrap();
        if let Some(full) = batch.add(upsert, *bytes) {
          written.push(full.upserts.len());
        }
      }
      written.push(batch.upserts.len());
      written
    };
    const MB: usize = 1024 * 1024;
    assert_eq!(batches(&[100; 10_001]), [10_000, 1]);
    assert_eq!(batches(&[3 * MB; 5]), [2, 2, 1]);
    assert_eq!(batches(&[4 * MB; 4]), [2, 2]);
    // A large one goes alone, also after small ones.
    assert_eq!(batches(&[16 * MB; 2]), [1, 1]);
    assert_eq!(batches(&[MB, MB, 15 * MB, MB, MB]), [2, 1, 2]);
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
      .join(format!("komodo-restore-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
  }

  /// The others are restored. After text which isn't UTF-8 nothing
  /// more is read.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn a_line_which_is_not_restored_is_named() {
    let uri = std::env::var("KOMODO_TEST_MONGO_URI").expect(
      "KOMODO_TEST_MONGO_URI: the throwaway MongoDB the ignored tests run against",
    );
    let client =
      mungos::mongodb::Client::with_uri_str(&uri).await.unwrap();
    let cut = "[Tag]: 1 line of the backup, the first one is line 2: it can't be read (Eof error in column 22)";
    let no_id = "[Tag]: 1 line of the backup, the first one is line 2: its document has no _id";
    let no_text = "[Tag]: Everything after line 1 of the backup, which can't be read: Unable to decode input as UTF8";
    for (name, line, ids, missing) in [
      (
        "cut",
        br#"{ "_id": "b", "name": "#.as_slice(),
        ["a", "c"].as_slice(),
        cut,
      ),
      ("no_id", br#"{ "name": "b" }"#, &["a", "c"], no_id),
      ("no_text", b"\xff", &["a"], no_text),
    ] {
      let db =
        client.database(&format!("komodo_test_restore_line_{name}"));
      db.drop().await.unwrap();
      let dir = temp_dir(name);
      let folder = dir.join("2026-12-01_01-00-00");
      std::fs::create_dir_all(&folder).unwrap();
      let lines = [br#"{ "_id": "a" }"#, line, br#"{ "_id": "c" }"#]
        .join(&b'\n');
      write_gzip(&folder.join("Tag.gz"), &lines).await;

      let restored =
        restore_into_empty(&db, &dir, Some(&folder)).await;
      let restored_ids = db
        .collection::<Document>("Tag")
        .distinct("_id", doc! {})
        .await
        .unwrap();
      let _ = std::fs::remove_dir_all(&dir);
      db.drop().await.unwrap();
      let ids =
        ids.iter().map(|id| Bson::from(*id)).collect::<Vec<_>>();
      assert_eq!(restored_ids, ids, "{name}");
      assert_eq!(restored.unwrap().missing, [missing]);
    }
  }

  /// A batch stops at the first document which can't be written.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn the_documents_of_a_failed_batch_are_counted() {
    let uri = std::env::var("KOMODO_TEST_MONGO_URI").expect(
      "KOMODO_TEST_MONGO_URI: the throwaway MongoDB the ignored tests run against",
    );
    let client =
      mungos::mongodb::Client::with_uri_str(&uri).await.unwrap();
    let db = client.database("komodo_test_restore_batch");
    db.drop().await.unwrap();
    // An index, without documents, is still an empty database.
    db.run_command(doc! {
      "createIndexes": "Tag",
      "indexes": [{ "key": { "name": 1 }, "name": "name", "unique": true }],
    })
    .await
    .unwrap();
    let dir = temp_dir("batch");
    let folder = dir.join("2026-12-01_01-00-00");
    std::fs::create_dir_all(&folder).unwrap();
    let lines = [
      br#"{ "_id": "a", "name": "x" }"#.as_slice(),
      br#"{ "_id": "b", "name": "x" }"#,
      br#"{ "_id": "c", "name": "y" }"#,
    ]
    .join(&b'\n');
    write_gzip(&folder.join("Tag.gz"), &lines).await;

    let restored = restore_into_empty(&db, &dir, Some(&folder)).await;
    let _ = std::fs::remove_dir_all(&dir);
    db.drop().await.unwrap();
    let [missing] = restored.unwrap().missing.try_into().unwrap();
    assert!(
      missing.starts_with(
        "[Tag]: Documents which couldn't be written, some or all of the 3 in the batches which failed. The first error is: "
      ),
      "{missing}"
    );
  }

  async fn write_gzip(path: &Path, content: &[u8]) {
    use async_compression::tokio::write::GzipEncoder;
    use tokio::io::AsyncWriteExt;

    let mut encoder = GzipEncoder::new(Vec::new());
    encoder.write_all(content).await.unwrap();
    encoder.shutdown().await.unwrap();
    std::fs::write(path, encoder.into_inner()).unwrap();
  }

  /// A document can take nearly 16 MB, which is all that MongoDB 7
  /// takes in one write. MongoDB 9 takes 32 MB, so there this passes
  /// with larger batches too.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn a_large_document_after_small_ones_is_restored() {
    let uri = std::env::var("KOMODO_TEST_MONGO_URI").expect(
      "KOMODO_TEST_MONGO_URI: the throwaway MongoDB the ignored tests run against",
    );
    let db = mungos::mongodb::Client::with_uri_str(&uri)
      .await
      .unwrap()
      .database("komodo_test_restore_large");
    db.drop().await.unwrap();

    const MB: usize = 1024 * 1024;
    let dir = temp_dir("large");
    let folder = dir.join("2026-12-01_01-00-00");
    std::fs::create_dir_all(&folder).unwrap();
    let mut backup = String::new();
    // Nearly 8 MB together, then a large one, and small ones again.
    let sizes = [vec![MB; 7], vec![15 * MB], vec![MB; 2]].concat();
    for (id, bytes) in sizes.iter().enumerate() {
      let document =
        serde_json::json!({ "_id": id, "text": "x".repeat(*bytes) });
      backup.push_str(&format!("{document}\n"));
    }
    write_gzip(&folder.join("Update.gz"), backup.as_bytes()).await;

    let restored = restore_into_empty(&db, &dir, Some(&folder)).await;
    let mut ids = db
      .collection::<Document>("Update")
      .distinct("_id", doc! {})
      .await
      .unwrap()
      .into_iter()
      .map(|id| id.as_i32().map(i64::from).or(id.as_i64()).unwrap())
      .collect::<Vec<_>>();
    ids.sort();
    let _ = std::fs::remove_dir_all(&dir);
    db.drop().await.unwrap();
    assert_eq!(ids, (0..10).collect::<Vec<_>>());
    assert_eq!(restored.unwrap().missing, [""; 0]);
  }

  /// The newest complete backup is restored by default, never a
  /// newer one which failed part way.
  #[tokio::test]
  async fn the_latest_restore_folder_is_complete() {
    let dir = temp_dir("latest");
    let e = pick_restore_folder(&dir, None).await.unwrap_err();
    assert!(e.to_string().contains("No backup folders"), "{e}");

    for name in ["2026-10-01_01-00-00", "2026-10-02_01-00-00"] {
      std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    // Only backups before the marker: restore says to pick one.
    let e = pick_restore_folder(&dir, None).await.unwrap_err();
    assert!(
      e.to_string().contains("`--folder 2026-10-02_01-00-00`"),
      "{e}"
    );

    super::super::folders::mark_complete(
      &dir.join("2026-10-01_01-00-00"),
      &[],
    )
    .await
    .unwrap();
    std::fs::create_dir_all(dir.join("lost+found")).unwrap();
    assert_eq!(
      pick_restore_folder(&dir, None).await.unwrap(),
      BackupFolder {
        path: dir.join("2026-10-01_01-00-00"),
        complete: true,
        started: false,
      }
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// Without a complete backup (K-D-2), the folder to pass is the
  /// newest made before v2.4 (no marker), never a newer failed one
  /// (STARTED alone, part of the collections), which the error calls
  /// failed. With only failed backups, the newest of them, said to
  /// be failed.
  #[tokio::test]
  async fn without_a_complete_backup_the_pre_marker_one_is_named() {
    let dir = temp_dir("no-complete");
    let started = async |name: &str| {
      std::fs::create_dir_all(dir.join(name)).unwrap();
      super::super::folders::mark_started(&dir.join(name))
        .await
        .unwrap();
    };
    started("2026-11-18_01-00-00").await;
    started("2026-11-17_01-00-00").await;
    // Only failed backups: the newest, failed.
    let e = pick_restore_folder(&dir, None).await.unwrap_err();
    let message = e.to_string();
    assert!(
      message.contains("'2026-11-18_01-00-00', failed"),
      "{message}"
    );
    assert!(
      message.contains("`--folder 2026-11-18_01-00-00`"),
      "{message}"
    );
    assert!(!message.contains("before v2.4"), "{message}");

    // Backups from before the markers, older than the failed ones.
    for name in ["2026-11-10_01-00-00", "2026-11-11_01-00-00"] {
      std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    let e = pick_restore_folder(&dir, None).await.unwrap_err();
    let message = e.to_string();
    assert!(
      message.contains("`--folder 2026-11-11_01-00-00`"),
      "{message}"
    );
    assert!(message.contains("before v2.4"), "{message}");
    assert!(
      message.contains(
        "The newer backup '2026-11-18_01-00-00' failed part way"
      ),
      "{message}"
    );
    assert!(!message.contains("--folder 2026-11-18"), "{message}");
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// A folder given is the one restored, relative to the backups
  /// folder or absolute, complete or not: the caller warns about an
  /// incomplete one.
  #[tokio::test]
  async fn a_given_restore_folder_is_taken_as_given() {
    let dir = temp_dir("given");
    for name in ["2026-10-01_01-00-00", "2026-10-02_01-00-00"] {
      std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    super::super::folders::mark_complete(
      &dir.join("2026-10-01_01-00-00"),
      &[],
    )
    .await
    .unwrap();
    let pick = async |folder: &Path| {
      pick_restore_folder(&dir, Some(folder)).await.unwrap()
    };
    assert_eq!(
      pick(Path::new("2026-10-02_01-00-00")).await,
      BackupFolder {
        path: dir.join("2026-10-02_01-00-00"),
        complete: false,
        started: false,
      }
    );
    assert_eq!(
      pick(Path::new("./2026-10-01_01-00-00")).await,
      BackupFolder {
        path: dir.join("2026-10-01_01-00-00"),
        complete: true,
        started: false,
      }
    );
    assert_eq!(
      pick(&dir.join("2026-10-01_01-00-00")).await,
      BackupFolder {
        path: dir.join("2026-10-01_01-00-00"),
        complete: true,
        started: false,
      }
    );
    // One which doesn't exist is no complete backup either (the
    // restore then fails to read it).
    assert!(!pick(Path::new("2026-10-03_01-00-00")).await.complete);
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// The shared Stats file, unless the folder has its own: then only
  /// that one, or the two would be restored over each other.
  #[tokio::test]
  async fn a_folders_own_stats_win_over_the_shared_ones() {
    let dir = temp_dir("stats");
    let folder = dir.join("before-upgrade");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(dir.join("Stats.gz"), "shared").unwrap();
    let stats = async || {
      get_restore_files(&dir, &folder)
        .await
        .unwrap()
        .into_iter()
        .map(|(_, path)| path)
        .collect::<Vec<_>>()
    };
    std::fs::write(folder.join("User.gz"), "users").unwrap();
    let mut files = stats().await;
    files.sort();
    assert_eq!(files, [dir.join("Stats.gz"), folder.join("User.gz")]);
    std::fs::write(folder.join("Stats.gz"), "own").unwrap();
    let mut files = stats().await;
    files.sort();
    assert_eq!(
      files,
      [folder.join("Stats.gz"), folder.join("User.gz")]
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// An empty or wrong `--folder` is no backup: restoring the shared
  /// Stats alone, or nothing, is no success.
  #[tokio::test]
  async fn a_folder_without_collections_is_refused() {
    let dir = temp_dir("no-collections");
    std::fs::write(dir.join("Stats.gz"), "shared").unwrap();
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    // The backups folder itself holds the shared Stats only.
    for folder in [dir.join("empty"), dir.clone()] {
      let e = get_restore_files(&dir, &folder).await.unwrap_err();
      let message = e.to_string();
      assert!(message.contains("holds no backup"), "{message}");
      assert!(message.contains(&format!("{folder:?}")), "{message}");
    }
    let _ = std::fs::remove_dir_all(&dir);
  }
}
