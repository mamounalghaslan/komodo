use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow};
use async_compression::tokio::write::GzipEncoder;
use futures_util::{
  SinkExt, Stream, StreamExt, TryStreamExt, stream::FuturesUnordered,
};
use mungos::mongodb::{
  Collection, Database,
  bson::{Document, RawDocumentBuf},
};
use tokio::io::{AsyncWrite, AsyncWriteExt, BufWriter};
use tokio_util::codec::{FramedWrite, LinesCodec};
use tracing::{error, info};

use super::folders::{mark_complete, mark_skipped, mark_started};

/// The backups are a full dump of the database. Secrets stay
/// ciphertext, but everything else is readable as is (user documents
/// with password hashes, resource configs, update logs), so they are
/// only readable by the user running the backup.
const BACKUP_DIR_MODE: u32 = 0o700;
const BACKUP_FILE_MODE: u32 = 0o600;

/// Core backs up on the runtime which serves everything else, and
/// compressing never waits on anything by itself: after this many
/// bytes of documents, a few milliseconds of work, the writer yields.
const YIELD_EVERY_BYTES: usize = 64 * 1024;

/// A backup of every collection.
#[derive(Debug)]
pub struct Backup {
  /// The number of documents backed up per collection, sorted by
  /// collection.
  pub counts: Vec<(String, usize)>,
  /// What the backup is missing, a line per collection: documents
  /// which can't be written as json (text which isn't UTF-8). The
  /// caller must not call the backup a success without saying so.
  pub skipped: Vec<String>,
}

/// Backs up every collection of `db` into `folder`, but for Stats,
/// which goes to `stats_file`. A document which can't be written is
/// skipped ([Backup::skipped]) and the folder still marked complete,
/// and that something is missing: one broken document must not cost
/// the backup of all others.
pub async fn backup_to(
  db: &Database,
  folder: &Path,
  stats_file: &Path,
) -> anyhow::Result<Backup> {
  let collections = db
    .list_collection_names()
    .await
    .context("Failed to list collections on source db")?;

  tokio::fs::DirBuilder::new()
    .recursive(true)
    .mode(BACKUP_DIR_MODE)
    .create(folder)
    .await
    .context("Failed to create backup folder")?;

  // Before any collection: a folder this backup leaves without the
  // completion marker is then told apart from a backup made before
  // the markers existed, which prune keeps (see prune_plan).
  if let Err(e) = mark_started(folder).await {
    // Nothing else is in it yet.
    let _ = tokio::fs::remove_dir(folder).await;
    return Err(e.context("Failed to mark the backup started"));
  }

  info!("Backing up to {folder:?}...");

  let mut handles = collections
    .into_iter()
    .map(|collection| {
      let source = db.collection::<RawDocumentBuf>(&collection);
      let file_path = if collection == "Stats" {
        stats_file.to_path_buf()
      } else {
        folder.join(format!("{collection}.gz"))
      };
      let handle =
        tokio::spawn(backup_collection(source, file_path.clone()));
      async move { (collection, file_path, handle.await) }
    })
    .collect::<FuturesUnordered<_>>();

  // Named in the error too: the caller may show it where the log
  // isn't, as Core does on the backup's Update.
  let mut errors = Vec::new();
  let mut counts = Vec::new();
  let mut skipped = Vec::new();
  while let Some((collection, file_path, res)) = handles.next().await
  {
    match res {
      Ok(Ok(Written {
        count,
        skipped: missing,
        first_skipped,
      })) => {
        if count > 0 {
          info!("[{collection}]: Backed up {count} items");
        }
        if missing > 0 {
          let line = format!(
            "[{collection}]: {missing} document{} can't be written and {} missing in the backup, the first one is {first_skipped}",
            if missing == 1 { "" } else { "s" },
            if missing == 1 { "is" } else { "are" },
          );
          error!("{line}");
          skipped.push(line);
        }
        counts.push((collection, count));
      }
      Ok(Err(e)) => {
        error!("[{collection}]: {e:#}");
        errors.push(format!("[{collection}]: {e:#}"));
      }
      // The task panicked, and left its file unfinished.
      Err(e) => {
        error!("[{collection}]: Backup task failed | {e:#}");
        errors.push(format!(
          "[{collection}]: Backup task failed | {e:#}"
        ));
        let _ = tokio::fs::remove_file(temp_path(&file_path)).await;
      }
    }
  }

  if !errors.is_empty() {
    // No completion marker: the folder holds only some collections,
    // restore doesn't pick it by default.
    return Err(anyhow!(
      "Finished backing up database with errors 🚨 {folder:?} is incomplete\n{}",
      errors.join("\n")
    ));
  }

  skipped.sort();
  if !skipped.is_empty() {
    mark_skipped(folder, &skipped).await.context(
      "Backed up every collection, but failed to mark that documents are missing",
    )?;
  }
  counts.sort();
  mark_complete(folder, &counts).await.context(
    "Backed up every collection, but failed to mark the backup complete",
  )?;
  info!("Finished backing up database ✅");
  Ok(Backup { counts, skipped })
}

/// What was written of a collection.
#[derive(Debug, Default)]
struct Written {
  count: usize,
  /// The number of documents left out.
  skipped: usize,
  /// The first of them, and why.
  first_skipped: String,
}

async fn backup_collection(
  source: Collection<RawDocumentBuf>,
  file_path: PathBuf,
) -> anyhow::Result<Written> {
  let documents = source
    .find(Document::new())
    .await
    .context("Failed to query source collection")?
    .map_err(|e| {
      anyhow::Error::from(e).context("Failed to get next document")
    });
  write_backup_file(documents, &file_path).await
}

/// Writes the documents to a gzip compressed file at `file_path`,
/// one json document per line, and gives what was written.
///
/// The file is written to a temporary path first, and only replaces
/// the one at `file_path` once complete. So a failed backup never
/// leaves a truncated file, which a restore would fail on, nor
/// replaces (or deletes) a complete one, like the Stats backup kept
/// across backups.
async fn write_backup_file(
  documents: impl Stream<Item = anyhow::Result<RawDocumentBuf>>,
  file_path: &Path,
) -> anyhow::Result<Written> {
  let temp_path = temp_path(file_path);
  let res = async {
    let written = write_gzip_lines(documents, &temp_path).await?;
    tokio::fs::rename(&temp_path, file_path)
      .await
      .with_context(|| {
        format!("Failed to move backup file to {file_path:?}")
      })?;
    anyhow::Ok(written)
  }
  .await;
  if res.is_err() {
    // Best effort, the next backup replaces it anyway.
    let _ = tokio::fs::remove_file(&temp_path).await;
  }
  res
}

async fn write_gzip_lines(
  documents: impl Stream<Item = anyhow::Result<RawDocumentBuf>>,
  path: &Path,
) -> anyhow::Result<Written> {
  // Left behind by a backup which was killed. Removed
  // first, so the new file is created owner only.
  match tokio::fs::remove_file(path).await {
    Ok(()) => {}
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
    Err(e) => {
      return Err(e).with_context(|| {
        format!("Failed to remove leftover file at {path:?}")
      });
    }
  }
  let file = tokio::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .mode(BACKUP_FILE_MODE)
    .open(path)
    .await
    .with_context(|| format!("Failed to create file at {path:?}"))?;
  let (written, file) = gzip_lines(documents, file).await?;
  file
    .sync_all()
    .await
    .context("Failed to sync file to disk")?;

  Ok(written)
}

/// Writes the documents to `writer` as gzip compressed json lines,
/// and gives what was written with the writer.
async fn gzip_lines<W: AsyncWrite + Unpin>(
  documents: impl Stream<Item = anyhow::Result<RawDocumentBuf>>,
  writer: W,
) -> anyhow::Result<(Written, W)> {
  let mut writer = FramedWrite::new(
    BufWriter::new(GzipEncoder::with_quality(
      writer,
      async_compression::Level::Best,
    )),
    LinesCodec::new(),
  );

  let mut documents = std::pin::pin!(documents);
  let mut written = Written::default();
  let mut since_yield = 0;
  while let Some(doc) = documents.try_next().await? {
    let line = match serde_json::to_string(&doc) {
      Ok(line) => line,
      Err(e) => {
        written.skipped += 1;
        if written.skipped == 1 {
          let id = doc
            .get_object_id("_id")
            .map(|id| id.to_hex())
            .unwrap_or_else(|_| String::from("without a usable _id"));
          written.first_skipped = format!("{id}: {e:#}");
        }
        continue;
      }
    };
    since_yield += line.len();
    // Only buffered, `send` would also flush the gzip
    // stream (and the file) after every document.
    writer
      .feed(line)
      .await
      .context("Failed to write document to file")?;
    written.count += 1;
    if since_yield >= YIELD_EVERY_BYTES {
      since_yield = 0;
      tokio::task::yield_now().await;
    }
  }

  <_ as SinkExt<String>>::flush(&mut writer)
    .await
    .context("Failed to flush writer")?;
  let mut writer = writer.into_inner();
  // Writes the end of the gzip stream,
  // without it the file is truncated.
  writer
    .shutdown()
    .await
    .context("Failed to finish writer compression")?;
  Ok((written, writer.into_inner().into_inner()))
}

/// Where the file is written before it is complete. Restore only
/// reads `.gz` files, so it never picks up a leftover one.
fn temp_path(file_path: &Path) -> PathBuf {
  let mut path = file_path.as_os_str().to_owned();
  path.push(".tmp");
  path.into()
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::PermissionsExt;

  use async_compression::tokio::bufread::GzipDecoder;
  use futures_util::stream;
  use mungos::mongodb::bson::doc;
  use tokio::io::{AsyncReadExt, BufReader};

  use super::*;

  fn documents(count: usize) -> Vec<anyhow::Result<RawDocumentBuf>> {
    (0..count)
      .map(|i| {
        Ok(
          RawDocumentBuf::from_document(
            &doc! { "name": format!("doc-{i}") },
          )
          .unwrap(),
        )
      })
      .collect()
  }

  async fn read_gzip(path: &Path) -> String {
    let file = tokio::fs::File::open(path).await.unwrap();
    let mut contents = String::new();
    GzipDecoder::new(BufReader::new(file))
      .read_to_string(&mut contents)
      .await
      .unwrap();
    contents
  }

  fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
  }

  /// A fresh temporary directory, removed when dropped.
  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "komodo-backup-test-{name}-{}",
        std::process::id()
      ));
      let _ = std::fs::remove_dir_all(&path);
      std::fs::create_dir_all(&path).unwrap();
      TestDir(path)
    }
  }

  impl Drop for TestDir {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.0);
    }
  }

  #[tokio::test]
  async fn writes_complete_owner_only_files() {
    let dir = TestDir::new("complete");
    let path = dir.0.join("Server.gz");
    let written =
      write_backup_file(stream::iter(documents(3)), &path)
        .await
        .unwrap();
    assert_eq!((written.count, written.skipped), (3, 0));
    let contents = read_gzip(&path).await;
    assert_eq!(contents.lines().count(), 3);
    assert!(contents.contains("\"name\":\"doc-2\""), "{contents}");
    assert_eq!(mode(&path), 0o600);
    assert!(!temp_path(&path).exists());
  }

  /// A failed backup (here the cursor failing) leaves the file
  /// of the backup before it as it was.
  #[tokio::test]
  async fn failed_backup_keeps_previous_file() {
    let dir = TestDir::new("failed");
    let path = dir.0.join("Stats.gz");
    write_backup_file(stream::iter(documents(2)), &path)
      .await
      .unwrap();
    let previous = std::fs::read(&path).unwrap();

    let mut failing = documents(5);
    failing.push(Err(anyhow!("Failed to get next document")));
    let e = write_backup_file(stream::iter(failing), &path)
      .await
      .unwrap_err();
    assert!(format!("{e:#}").contains("next document"), "{e:#}");
    assert_eq!(std::fs::read(&path).unwrap(), previous);
    assert!(!temp_path(&path).exists());
  }

  /// Text which isn't UTF-8 has no json form: such a document is
  /// left out, and named.
  #[tokio::test]
  async fn a_document_which_cannot_be_written_is_named() {
    let dir = TestDir::new("skipped");
    let path = dir.0.join("Server.gz");
    let id = mungos::mongodb::bson::oid::ObjectId::new();
    let mut bytes =
      RawDocumentBuf::from_document(&doc! { "_id": id, "name": "~" })
        .unwrap()
        .into_bytes();
    let at = bytes.iter().rposition(|byte| *byte == b'~').unwrap();
    bytes[at] = 0xff;
    let mut all = documents(2);
    all.insert(1, Ok(RawDocumentBuf::from_bytes(bytes).unwrap()));
    let written =
      write_backup_file(stream::iter(all), &path).await.unwrap();
    assert_eq!((written.count, written.skipped), (2, 1));
    assert!(
      written.first_skipped.starts_with(&id.to_hex()),
      "{}",
      written.first_skipped
    );
    assert_eq!(read_gzip(&path).await.lines().count(), 2);
  }

  /// A file left by a backup which was killed is replaced,
  /// and the new one is still owner only.
  #[tokio::test]
  async fn replaces_leftover_temp_file() {
    let dir = TestDir::new("leftover");
    let path = dir.0.join("User.gz");
    let temp = temp_path(&path);
    std::fs::write(&temp, "partial").unwrap();
    std::fs::set_permissions(
      &temp,
      std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    write_backup_file(stream::iter(documents(1)), &path)
      .await
      .unwrap();
    assert_eq!(read_gzip(&path).await.lines().count(), 1);
    assert_eq!(mode(&path), 0o600);
    assert!(!temp.exists());
  }

  /// The other tasks of the runtime get turns while documents are
  /// compressed, also when nothing makes the writer wait: here the
  /// documents are ready at once and the output goes nowhere. (A
  /// file gives turns too, but only while a write is unfinished.)
  #[tokio::test(flavor = "current_thread")]
  async fn compressing_lets_other_tasks_run() {
    use std::sync::{
      Arc,
      atomic::{AtomicUsize, Ordering},
    };
    let turns = Arc::new(AtomicUsize::new(0));
    let other = tokio::spawn({
      let turns = turns.clone();
      async move {
        loop {
          turns.fetch_add(1, Ordering::Relaxed);
          tokio::task::yield_now().await;
        }
      }
    });
    // The turns taken when each document was asked for.
    let mut seen = Vec::new();
    let documents = stream::iter((0..200).map(|_| {
      seen.push(turns.load(Ordering::Relaxed));
      Ok(
        RawDocumentBuf::from_document(
          &doc! { "text": "a".repeat(10_000) },
        )
        .unwrap(),
      )
    }));
    gzip_lines(documents, tokio::io::sink()).await.unwrap();
    other.abort();
    // 2 MB, a turn every 64 KiB.
    let during = seen[199] - seen[0];
    assert!(during >= 20, "{during}");
  }

  #[tokio::test]
  async fn file_creation_failure_is_an_error() {
    let dir = TestDir::new("missing");
    let path = dir.0.join("does-not-exist").join("Server.gz");
    assert!(
      write_backup_file(stream::iter(documents(1)), &path)
        .await
        .is_err()
    );
  }
}
