use anyhow::{Context, anyhow};
use database::{
  encryption::updates::{
    CURRENT_TOML, MAX_UPDATE_BYTES, PREV_TOML, SEALED, UpdateTexts,
    open_stored_async, seal_texts, sealed_document, sealed_overhead,
    shorten_middle, shortened_len, work_on_texts,
  },
  mungos::{
    by_id::{find_one_by_id, update_one_by_id},
    mongodb::{
      Collection,
      bson::{
        Bson, Document, doc, from_document, oid::ObjectId,
        to_document,
      },
    },
  },
};
use formatting::format_serror;
use komodo_client::entities::{
  Operation, ResourceTarget, Version, komodo_timestamp,
  permission::PermissionLevel,
  update::{Update, UpdateListItem, UpdateStatus},
  user::User,
};
use serde::Deserialize;

use crate::{
  encryption, helpers::status::Forbidden,
  permission::check_user_target_access, state::db_client,
};

use super::channel::update_channel;

pub fn make_update(
  target: impl Into<ResourceTarget>,
  operation: Operation,
  user: &User,
) -> Update {
  Update {
    start_ts: komodo_timestamp(),
    target: target.into(),
    operation,
    operator: user.id.clone(),
    success: true,
    ..Default::default()
  }
}

pub async fn add_update(update: Update) -> anyhow::Result<String> {
  let update = insert_update(&db_client().updates, update).await?;
  let id = update.id.clone();
  // The broadcast never fails the write it follows.
  let _ = send_update(update_list_item(update).await).await;
  Ok(id)
}

pub async fn add_update_without_send(
  update: &Update,
) -> anyhow::Result<String> {
  let update =
    insert_update(&db_client().updates, update.clone()).await?;
  Ok(update.id)
}

/// Inserts the Update as it is stored ([stored_update]), under an id
/// generated here (unless it has one): its texts are sealed bound to
/// it, before MongoDB would assign one. Gives what its list item
/// shows (with the id).
pub async fn insert_update(
  updates: &Collection<Update>,
  mut update: Update,
) -> anyhow::Result<UpdateListFields> {
  if update.id.is_empty() {
    update.id = ObjectId::new().to_hex();
  }
  let (document, fields) = store_update(update).await?;
  updates
    .clone_with_type::<Document>()
    .insert_one(&document)
    .await
    .context("failed to insert update into db")?;
  Ok(fields)
}

pub async fn update_update(update: Update) -> anyhow::Result<()> {
  let (document, fields) = store_update(update).await?;
  update_one_by_id(
    &db_client().updates,
    &fields.id,
    rewrite(document),
    None,
  )
  .await
  .context(
    "failed to update the update on db. the update was deleted",
  )?;
  // The broadcast never fails the write it follows.
  let _ = send_update(update_list_item(fields).await).await;
  Ok(())
}

/// The keys of an Update's document which hold texts, besides its
/// logs: the tomls in their own places, and the texts sealed
/// together.
const TEXT_KEYS: [&str; 3] = [PREV_TOML, CURRENT_TOML, SEALED];

/// The statement which writes a stored Update ([stored_update]) over
/// the one on the database: every field it has is set (the logs as a
/// whole), and the [TEXT_KEYS] it doesn't have are removed. So no
/// text of the Update as it was stored before stays next to the ones
/// sealed now: a toml in its own place (the stored form never has
/// one), or texts sealed together when it has none any more.
fn rewrite(document: Document) -> Document {
  let unset = TEXT_KEYS
    .into_iter()
    .filter(|key| !document.contains_key(*key))
    .map(|key| (key.to_string(), Bson::from("")))
    .collect::<Document>();
  let mut statement = doc! { "$set": document };
  if !unset.is_empty() {
    statement.insert("$unset", unset);
  }
  statement
}

/// The Update as it is written to the database, and what its list
/// item shows: its logs shortened to fit ([fit_update_size]), and its
/// texts taken from their places and sealed together at
/// [SEALED] ([take_texts]). They quote what the operation worked on
/// (eg. a config's environment, the `docker run` command line with
/// it, a deploy's resolved compose config), which is stored encrypted
/// on the resources, and an Update is no reason to store it in
/// plaintext. An Update without any text stores nothing there.
pub(crate) fn stored_update(
  mut update: Update,
) -> anyhow::Result<(Document, UpdateListFields)> {
  if update.id.is_empty() {
    return Err(anyhow!("Update has no id to bind its texts to"));
  }
  fit_update_size(&mut update);
  let texts = take_texts(&mut update);
  let mut document =
    to_document(&update).context("Failed to serialize the Update")?;
  if !texts.is_empty() {
    let sealed = seal_texts(&encryption::keys(), &texts, &update.id)?;
    document.insert(SEALED, sealed_document(sealed));
  }
  Ok((document, UpdateListFields::from(update)))
}

/// [stored_update], on the blocking pool when the Update holds much
/// text ([work_on_texts]): the output of an execution can be
/// megabytes, which take a tenth of a second and more to compress,
/// and every execution writes its Update again after each stage.
async fn store_update(
  update: Update,
) -> anyhow::Result<(Document, UpdateListFields)> {
  let bytes = texts(&update).map(String::len).sum::<usize>();
  work_on_texts(Some(bytes), move || stored_update(update)).await?
}

/// Takes the texts of an Update from their places, which are left
/// empty: the tomls of a config change, and each log's command and
/// output. Command output can be any text, also one which looks
/// encrypted: sealed with the others, it reads back as it is.
fn take_texts(update: &mut Update) -> UpdateTexts {
  use std::mem::take;
  let mut texts = UpdateTexts::default();
  texts.prev_toml = take(&mut update.prev_toml);
  texts.current_toml = take(&mut update.current_toml);
  texts.logs = update
    .logs
    .iter_mut()
    .map(|log| {
      [
        take(&mut log.command),
        take(&mut log.stdout),
        take(&mut log.stderr),
      ]
    })
    .collect();
  texts
}

/// Puts the texts which were sealed together back into their places:
/// each into a place which is empty. A text stored in its own place
/// (plaintext, see [put_opened]) stays.
fn put_texts(update: &mut Update, mut texts: UpdateTexts) {
  fn put(place: &mut String, text: &mut String) {
    if place.is_empty() {
      *place = std::mem::take(text);
    }
  }
  put(&mut update.prev_toml, &mut texts.prev_toml);
  put(&mut update.current_toml, &mut texts.current_toml);
  for (log, [command, stdout, stderr]) in
    update.logs.iter_mut().zip(&mut texts.logs)
  {
    put(&mut log.command, command);
    put(&mut log.stdout, stdout);
    put(&mut log.stderr, stderr);
  }
}

/// The texts of an Update: the tomls of a config change, and each
/// log's command and output.
fn texts(update: &Update) -> impl Iterator<Item = &String> {
  [&update.prev_toml, &update.current_toml].into_iter().chain(
    update
      .logs
      .iter()
      .flat_map(|log| [&log.command, &log.stdout, &log.stderr]),
  )
}

/// Shown in place of each log's output when the texts of an Update
/// don't decrypt ([put_opened]): empty logs would read as a run
/// without output.
const UNREADABLE_TEXTS: &str = "The texts of this Update can't be decrypted: they are encrypted with a key which is not configured, or were changed on the database.";

/// An Update as read from the database, the texts sealed together not
/// opened yet ([SealedUpdate::open]). What tells who may read it (its
/// target) is stored in plaintext, so a read for a user (GetUpdate)
/// checks that first: opening the texts is the
/// work of decrypting and inflating up to 15 MiB, which a user without
/// access to the target must not get done.
pub struct SealedUpdate {
  /// Its texts are the ones stored in their own places only.
  update: Update,
  /// What the document held at [SEALED].
  sealed: Option<Bson>,
}

impl SealedUpdate {
  /// Reads the stored document, without opening anything.
  pub fn from_document(
    mut document: Document,
  ) -> anyhow::Result<SealedUpdate> {
    let sealed = document.remove(SEALED);
    let update = from_document::<Update>(document)
      .context("Failed to read the Update")?;
    Ok(SealedUpdate { update, sealed })
  }

  pub fn target(&self) -> &ResourceTarget {
    &self.update.target
  }

  /// The Update with its texts opened into their places
  /// ([put_opened]), on the blocking pool when they are large
  /// ([open_stored_async]).
  pub async fn open(self) -> Update {
    let SealedUpdate { mut update, sealed } = self;
    let opened = open_stored_async(
      encryption::keys(),
      sealed,
      update.id.clone(),
    )
    .await;
    put_opened(&mut update, opened);
    update
  }
}

/// The Update a stored document holds, its texts opened
/// ([SealedUpdate::open]): how the tests read what was stored.
#[cfg(test)]
pub(crate) async fn read_update(
  document: Document,
) -> anyhow::Result<Update> {
  Ok(SealedUpdate::from_document(document)?.open().await)
}

/// Puts the texts opened from an Update's document (`opened`, from
/// what it held at [SEALED]) into their places:
///
/// - The texts sealed together (as 2.4 stores them) go into their
///   places.
/// - A text stored in its own place is plaintext, and stays there as
///   it is: an Update written before 2.4, or a log pushed onto the
///   stored Update (the startup cleanup's). The background pass of
///   each start seals those with the others
///   ([encryption::spawn_update_pass]), and they read the same before
///   and after.
///
/// Texts which fail to decrypt (tampered, or sealed under a key which
/// is no longer configured) are logged, and leave [UNREADABLE_TEXTS]
/// as the output of each log without one. Reading one broken Update
/// never fails.
fn put_opened(
  update: &mut Update,
  opened: anyhow::Result<Option<UpdateTexts>>,
) {
  match opened {
    Ok(Some(texts)) => put_texts(update, texts),
    Ok(None) => {}
    Err(e) => {
      for log in &mut update.logs {
        if log.stdout.is_empty() && log.stderr.is_empty() {
          log.stdout = String::from(UNREADABLE_TEXTS);
        }
      }
      warn!("Update {} | texts failed to decrypt | {e:#}", update.id);
    }
  }
}

/// Whether `user` may read the texts of an Update of `target`: admins,
/// and users with Write on it. The target may be gone since: then only
/// the permissions on every resource of its type count, see
/// [check_user_target_access].
pub async fn can_read_texts(
  target: &ResourceTarget,
  user: &User,
) -> anyhow::Result<bool> {
  if user.admin {
    return Ok(true);
  }
  let write = PermissionLevel::Write.into();
  match check_user_target_access(target, user, write).await {
    Ok(()) => Ok(true),
    Err(e) if e.downcast_ref::<Forbidden>().is_some() => Ok(false),
    Err(e) => Err(e),
  }
}

/// Shown in place of the texts [hide_texts] removes.
const HIDDEN_TEXT: &str = "Hidden: needs Write.";

/// Takes the texts out of an Update, for a user who may not read them
/// ([can_read_texts]): its tomls, and the command and output of its
/// logs. Those of 2.4 quote configs, environments and files, with
/// secrets in plaintext. 2.4 masked the values of its Variables in
/// them, and those can't be told from the rest any more.
pub fn hide_texts(update: &mut Update) {
  let logs = update.logs.iter_mut().flat_map(|log| {
    [&mut log.command, &mut log.stdout, &mut log.stderr]
  });
  for text in [&mut update.prev_toml, &mut update.current_toml]
    .into_iter()
    .chain(logs)
  {
    if !text.is_empty() {
      *text = String::from(HIDDEN_TEXT);
    }
  }
}

/// The Update with the id as stored, its texts not opened yet
/// ([SealedUpdate]).
pub async fn find_sealed_update(
  id: &str,
) -> anyhow::Result<Option<SealedUpdate>> {
  let updates = db_client().updates.clone_with_type::<Document>();
  find_one_by_id(&updates, id)
    .await?
    .map(SealedUpdate::from_document)
    .transpose()
}

/// The Update with the id, its texts opened ([SealedUpdate::open]).
pub async fn find_update(id: &str) -> anyhow::Result<Option<Update>> {
  match find_sealed_update(id).await? {
    Some(update) => Ok(Some(update.open().await)),
    None => Ok(None),
  }
}

/// Command output is not limited in size. An Update which would be
/// too large to store (eg. an agent logging tens of MB) has its largest
/// log outputs shortened, keeping the start and end of each, rather
/// than failing the write (and with it, the execution). The size is
/// the one of the Update with its texts in their places, about 15 MiB
/// of them: sealed together they are compressed and never longer (but
/// for [sealed_overhead]), so the Update is stored within the limit
/// however little they compress, and reads back within it as well.
fn fit_update_size(update: &mut Update) {
  let overhead = sealed_overhead(2 + 3 * update.logs.len());
  // Cheap upper bound first: most Updates are far below the limit.
  let approx = texts(update).map(String::len).sum::<usize>()
    + update
      .logs
      .iter()
      .map(|log| log.stage.len() + 128)
      .sum::<usize>()
    + overhead
    + 4096;
  if approx <= MAX_UPDATE_BYTES {
    return;
  }
  loop {
    let Ok(bytes) = database::bson::to_vec(&*update) else {
      return;
    };
    let size = bytes.len() + overhead;
    if size <= MAX_UPDATE_BYTES {
      return;
    }
    let excess = size - MAX_UPDATE_BYTES;
    let Some(largest) = update
      .logs
      .iter_mut()
      .flat_map(|log| [&mut log.stdout, &mut log.stderr])
      .max_by_key(|output| output.len())
    else {
      return;
    };
    // Nothing worth cutting left, the write fails as it would have.
    let Some(keep) = shortened_len(largest.len(), excess) else {
      return;
    };
    shorten_middle(largest, keep);
  }
}

/// The list item an Update is broadcast as. Its operator is looked up
/// for the username: one which is gone (eg. a workload user removed
/// with its rule while its execution ran) is listed as "unknown", as
/// ListUpdates does, rather than failing the write it follows.
async fn update_list_item(
  update: UpdateListFields,
) -> UpdateListItem {
  let username = if User::is_service_user(&update.operator) {
    None
  } else {
    find_one_by_id(&db_client().users, &update.operator)
      .await
      .inspect_err(|e| {
        warn!(
          "Failed to query the operator of Update {} | {e:#}",
          update.id
        )
      })
      .ok()
      .flatten()
      .map(|user| user.username)
  };
  update.into_list_item(username)
}

/// The fields of an [Update] its list item shows. Updates are
/// listed without their logs and tomls, which can be megabytes.
#[derive(Deserialize)]
pub struct UpdateListFields {
  #[serde(
    rename = "_id",
    with = "database::mungos::mongodb::bson::serde_helpers::hex_string_as_object_id"
  )]
  pub id: String,
  pub operation: Operation,
  pub start_ts: i64,
  pub success: bool,
  pub operator: String,
  pub target: ResourceTarget,
  pub status: UpdateStatus,
  #[serde(default)]
  pub no_op: bool,
  #[serde(default)]
  pub version: Version,
  #[serde(default)]
  pub other_data: String,
}

impl From<Update> for UpdateListFields {
  fn from(update: Update) -> Self {
    UpdateListFields {
      id: update.id,
      operation: update.operation,
      start_ts: update.start_ts,
      success: update.success,
      operator: update.operator,
      target: update.target,
      status: update.status,
      no_op: update.no_op,
      version: update.version,
      other_data: update.other_data,
    }
  }
}

impl UpdateListFields {
  /// The list item, its operator listed as `username`: a service
  /// user by its own name (the operator), a user which doesn't exist
  /// anymore (`None`) as "unknown".
  pub fn into_list_item(
    self,
    username: Option<String>,
  ) -> UpdateListItem {
    let username = if User::is_service_user(&self.operator) {
      self.operator.clone()
    } else {
      username.unwrap_or_else(|| String::from("unknown"))
    };
    UpdateListItem {
      id: self.id,
      operation: self.operation,
      start_ts: self.start_ts,
      success: self.success,
      operator: self.operator,
      target: self.target,
      // Looked up by the lists, for the targets of removed types.
      target_name: None,
      status: self.status,
      no_op: self.no_op,
      version: self.version,
      other_data: self.other_data,
      username,
    }
  }
}

async fn send_update(update: UpdateListItem) -> anyhow::Result<()> {
  update_channel().sender.lock().await.send(update)?;
  Ok(())
}

/// If the call to .resolve returns Err, the update may not be closed.
/// This will ensure it is closed with error log attached.
pub(crate) async fn handle_resolve_result(
  res: anyhow::Result<Update>,
  update_id: &str,
) -> anyhow::Result<Update> {
  match res {
    Ok(res) => Ok(res),
    Err(e) => finalize_update_with_error(update_id, &e).await,
  }
}

/// Finalizes the stored Update of an execution whose `.resolve`
/// returned Err, with the error attached, so it isn't left
/// In Progress (see [handle_resolve_result]).
pub(crate) async fn finalize_update_with_error(
  update_id: &str,
  e: &anyhow::Error,
) -> anyhow::Result<Update> {
  let mut update = find_update(update_id)
    .await
    .context("Failed to query to db")?
    .context("no update exists with given id")?;
  update.push_error_log("Execution error", format_serror(&e.into()));
  update.finalize();
  update_update(update.clone()).await?;
  Ok(update)
}

#[cfg(test)]
mod tests {
  use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  };

  use komodo_client::entities::update::Log;

  use super::*;

  /// The broadcast list item and ListUpdates show an Update's
  /// operator alike, a gone user as "unknown" rather than an error.
  #[test]
  fn list_items_name_the_operator() {
    let item = |operator: &str, username: Option<&str>| {
      UpdateListFields::from(Update {
        operator: operator.to_string(),
        ..Default::default()
      })
      .into_list_item(username.map(str::to_string))
      .username
    };
    assert_eq!(item("65f0c0ffee65f0c0ffee65f0", Some("max")), "max");
    assert_eq!(item("65f0c0ffee65f0c0ffee65f0", None), "unknown");
    // A service user is listed by its own name.
    assert_eq!(item("Procedure", None), "Procedure");
  }

  /// The Update as it is stored.
  fn stored(update: &Update) -> Document {
    let mut update = update.clone();
    if update.id.is_empty() {
      update.id = ObjectId::new().to_hex();
    }
    stored_update(update).unwrap().0
  }

  fn size(document: &Document) -> usize {
    database::bson::to_vec(document).unwrap().len()
  }

  /// Text of `len` bytes which repeats nothing: it takes most of its
  /// length compressed.
  fn noise(len: usize) -> String {
    let mut state = 0x9e3779b97f4a7c15u64;
    (0..len)
      .map(|_| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        char::from(b'!' + (state % 90) as u8)
      })
      .collect()
  }

  #[test]
  fn oversized_update_logs_are_shortened_to_fit() {
    crate::encryption::init_test_keys();
    let mut update = Update {
      logs: vec![
        Log::simple("Small", String::from("ok")),
        Log::simple("Build", "é".repeat(7 * 1024 * 1024)),
        Log::error("Push", "x".repeat(2 * 1024 * 1024)),
      ],
      ..Default::default()
    };
    fit_update_size(&mut update);
    // With its texts in place it fits, so it reads back within the
    // limit; stored (they compress) it is far below.
    let plain = database::bson::to_vec(&update).unwrap().len();
    assert!(plain <= MAX_UPDATE_BYTES, "{plain}");
    assert!(plain > 14 * 1024 * 1024, "{plain}");
    assert!(size(&stored(&update)) < 1024 * 1024);
    // The start and end of the big output are kept, with a note.
    let build = &update.logs[1].stdout;
    assert!(build.starts_with('é') && build.ends_with('é'));
    assert!(build.contains("bytes of output removed"));
    // Small outputs are untouched.
    assert_eq!(update.logs[0].stdout, "ok");
    assert_eq!(update.logs[2].stderr.len(), 2 * 1024 * 1024);

    // Output which hardly compresses is stored within the limit too.
    let mut noisy = Update {
      logs: vec![Log::simple("Build", noise(16 * 1024 * 1024))],
      ..Default::default()
    };
    fit_update_size(&mut noisy);
    assert!(noisy.logs[0].stdout.contains("bytes of output removed"));
    let stored_size = size(&stored(&noisy));
    assert!(stored_size <= MAX_UPDATE_BYTES, "{stored_size}");
    assert!(stored_size > 10 * 1024 * 1024, "{stored_size}");

    // An Update under the limit is left as it is: 13 MiB of output.
    let mut whole = Update {
      logs: vec![Log::simple("Build", "x".repeat(13 * 1024 * 1024))],
      ..Default::default()
    };
    fit_update_size(&mut whole);
    assert_eq!(whole.logs[0].stdout.len(), 13 * 1024 * 1024);
    assert!(size(&stored(&whole)) < 1024 * 1024);
  }

  const ENVIRONMENT: &str = "DB_PASSWORD=hunter2";

  /// An Update with each kind of text set, as an earlier version
  /// logged a Repo's config change, a Deployment's deploy and a
  /// Build's dockerfile write.
  fn update_with_every_text() -> Update {
    let mut update = Update {
      id: ObjectId::new().to_hex(),
      operation: Operation::Removed(String::from("UpdateRepo")),
      target: ResourceTarget::Removed {
        r#type: String::from("Repo"),
        id: String::from("repo-id"),
      },
      prev_toml: String::from(
        "[[repo]]\nname = \"api\"\n[repo.config]\nenvironment = \"\"\n",
      ),
      current_toml: format!(
        "[[repo]]\nname = \"api\"\n[repo.config]\nenvironment = \"{ENVIRONMENT}\"\n"
      ),
      ..Default::default()
    };
    update.push_simple_log(
      "Config",
      format!("{{ \"environment\": \"{ENVIRONMENT}\" }}"),
    );
    update.logs.push(Log {
      stage: String::from("Docker Run"),
      command: String::from(
        "docker run -d --name api --env DB_PASSWORD=\"hunter2\" api:1",
      ),
      stdout: String::from("container-id"),
      stderr: String::from("warning: DB_PASSWORD=hunter2"),
      success: true,
      ..Default::default()
    });
    update.push_simple_log(
      "Dockerfile to write",
      String::from("FROM alpine\nARG TOKEN=ghp_dockerfile_secret\n"),
    );
    update
  }

  /// The bytes of `document` hold none of the `texts`.
  fn holds_none(document: &Document, texts: &[&str]) {
    let raw = database::bson::to_vec(document).unwrap();
    for text in texts {
      assert!(
        !raw.windows(text.len()).any(|w| w == text.as_bytes()),
        "{text}: {document}"
      );
    }
  }

  const SECRETS: [&str; 5] = [
    "hunter2",
    "ghp_dockerfile_secret",
    "environment",
    "docker run",
    "container-id",
  ];

  /// K10-1: the stored Update (as the writers store it) holds none of
  /// its texts in plaintext: not the environment in its tomls and
  /// logs, nor the `--env` value of the `docker run` command line,
  /// nor the dockerfile. They are sealed together at `sealed`, their
  /// places empty; the rest is stored as it is, and the Update reads
  /// back as it was.
  #[tokio::test]
  async fn stored_updates_hold_no_plaintext_texts() {
    crate::encryption::init_test_keys();
    let update = update_with_every_text();
    let (document, fields) = stored_update(update.clone()).unwrap();
    assert_eq!(fields.id, update.id);
    holds_none(&document, &SECRETS);
    // The tomls take no place, the logs keep theirs, empty.
    assert!(!document.contains_key("prev_toml"));
    assert!(!document.contains_key("current_toml"));
    let logs = document.get_array("logs").unwrap();
    assert_eq!(logs.len(), 3);
    for log in logs {
      let log = log.as_document().unwrap();
      for text in ["command", "stdout", "stderr"] {
        assert_eq!(log.get_str(text).unwrap(), "", "{text}");
      }
    }
    // Stage names, the target and the run are stored as they are.
    let stages = logs
      .iter()
      .map(|log| log.as_document().unwrap().get_str("stage").unwrap())
      .collect::<Vec<_>>();
    assert_eq!(
      stages,
      ["Config", "Docker Run", "Dockerfile to write"]
    );
    assert!(
      logs[1].as_document().unwrap().get_bool("success").unwrap()
    );
    assert_eq!(document.get_str("operation").unwrap(), "UpdateRepo");
    assert_eq!(
      document
        .get_document("target")
        .unwrap()
        .get_str("id")
        .unwrap(),
      "repo-id"
    );
    // One value for all the texts, under the key's id.
    let sealed = document.get_document(SEALED).unwrap();
    assert_eq!(
      sealed.keys().collect::<Vec<_>>(),
      ["v", "kid", "key", "data"]
    );
    assert_eq!(
      sealed.get_str("kid").unwrap(),
      crate::encryption::keys().current_id().to_string()
    );

    // Read back: opened to the texts written.
    let read = read_update(document.clone()).await.unwrap();
    assert_eq!(
      serde_json::to_value(&read).unwrap(),
      serde_json::to_value(&update).unwrap()
    );

    // Bound to its Update: under another id nothing opens.
    let mut moved = document;
    moved.insert("_id", ObjectId::new());
    let read = read_update(moved).await.unwrap();
    assert_eq!(read.current_toml, "");
    assert_eq!(read.logs[1].command, "");
    for log in &read.logs {
      assert_eq!(log.stdout, UNREADABLE_TEXTS);
    }

    // Output which looks encrypted is text like any other.
    let mut looks_sealed = Update {
      id: ObjectId::new().to_hex(),
      ..Default::default()
    };
    looks_sealed.push_simple_log(
      "Dump",
      String::from("enc:v1:0123456789abcdef:AA:AA:AA:AA"),
    );
    let read = read_update(stored(&looks_sealed)).await.unwrap();
    assert_eq!(read.logs[0].stdout, looks_sealed.logs[0].stdout);

    // Without any text nothing is sealed.
    let mut empty = Update {
      id: ObjectId::new().to_hex(),
      ..Default::default()
    };
    empty.logs.push(Log::default());
    let document = stored(&empty);
    assert!(!document.contains_key(SEALED));
    let read = read_update(document).await.unwrap();
    assert_eq!(read.logs.len(), 1);
    assert_eq!(read.logs[0].stdout, "");
  }

  /// A stored Update is written over the one on the database with
  /// every text key it doesn't have removed, so that no text of
  /// before stays next to the ones sealed now.
  #[test]
  fn rewrites_remove_the_text_keys_an_update_no_longer_has() {
    crate::encryption::init_test_keys();
    let update = update_with_every_text();
    let statement = rewrite(stored(&update));
    let set = statement.get_document("$set").unwrap();
    assert!(set.contains_key(SEALED));
    assert_eq!(set.get_array("logs").unwrap().len(), 3);
    assert_eq!(
      statement.get_document("$unset").unwrap(),
      &doc! { "prev_toml": "", "current_toml": "" }
    );
    // Without texts: the sealed ones of before go too.
    let empty = Update {
      id: ObjectId::new().to_hex(),
      ..Default::default()
    };
    let statement = rewrite(stored(&empty));
    assert_eq!(
      statement.get_document("$unset").unwrap(),
      &doc! { "prev_toml": "", "current_toml": "", "sealed": "" }
    );
    assert!(
      !statement.get_document("$set").unwrap().contains_key(SEALED)
    );
  }

  /// An Update stored before 2.4 (plaintext) reads as it is, also a
  /// text which reads like an encrypted value: nothing is opened in
  /// its own place. A log pushed in plaintext onto an Update of 2.4
  /// reads with the sealed ones.
  #[tokio::test]
  async fn updates_stored_in_other_forms_still_read() {
    crate::encryption::init_test_keys();
    let update = update_with_every_text();
    let as_written = serde_json::to_value(&update).unwrap();

    // Before 2.4: the document is the Update.
    let mut plain = to_document(&update).unwrap();
    let read = read_update(plain.clone()).await.unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), as_written);
    // Output which looks encrypted is output: read as it is stored.
    let looks_sealed = "enc:v1:0123456789abcdef:AA:AA:AA:AA";
    let logs = plain.get_array_mut("logs").unwrap();
    logs[1]
      .as_document_mut()
      .unwrap()
      .insert("stdout", looks_sealed);
    let read = read_update(plain).await.unwrap();
    assert_eq!(read.logs[1].stdout, looks_sealed);
    assert_eq!(read.logs[1].command, update.logs[1].command);
    assert_eq!(read.current_toml, update.current_toml);

    // As 2.4 stores it, with a log pushed in plaintext (the startup
    // cleanup of in progress Updates).
    let mut document = stored(&update);
    let pushed =
      Log::error("Komodo shutdown", String::from("shutdown"));
    document
      .get_array_mut("logs")
      .unwrap()
      .push(Bson::Document(to_document(&pushed).unwrap()));
    let read = read_update(document.clone()).await.unwrap();
    assert_eq!(read.logs.len(), 4);
    assert_eq!(read.logs[3].stderr, "shutdown");
    assert_eq!(read.logs[1].command, update.logs[1].command);
    assert_eq!(read.current_toml, update.current_toml);

    // Sealed texts in a form this version doesn't know (a later
    // one's): the read goes through, the logs say why they are empty,
    // and the pushed log shows as it is stored.
    document.get_document_mut(SEALED).unwrap().insert("v", 2);
    let read = read_update(document).await.unwrap();
    assert_eq!(read.logs.len(), 4);
    for log in &read.logs[..3] {
      assert_eq!(log.stdout, UNREADABLE_TEXTS);
    }
    assert_eq!(read.logs[3].stdout, "");
    assert_eq!(read.logs[3].stderr, "shutdown");
    assert_eq!(read.current_toml, "");
  }

  /// Runs `work`, and tells whether it let the other tasks of this
  /// runtime (one thread, in a test) run before it was done: whether
  /// it handed what it does to the blocking pool and waited for it,
  /// rather than doing it on this thread.
  async fn yields<T>(work: impl Future<Output = T>) -> (T, bool) {
    let ran = Arc::new(AtomicBool::new(false));
    tokio::spawn({
      let ran = ran.clone();
      async move { ran.store(true, Ordering::SeqCst) }
    });
    let out = work.await;
    (out, ran.load(Ordering::SeqCst))
  }

  /// K-A-2: the texts of a large Update are sealed and opened on the
  /// blocking pool, so the thread of the async runtime goes on with
  /// its other tasks meanwhile: output which repeats nothing (long
  /// sealed), and output which repeats one line (short sealed, long
  /// unpacked). A small Update stays on this thread. Each reads back
  /// as it was written.
  #[tokio::test]
  async fn large_updates_are_sealed_and_opened_off_the_runtime() {
    crate::encryption::init_test_keys();
    let small = update_with_every_text();
    let mut noisy = update_with_every_text();
    noisy.push_simple_log("Build", noise(200_000));
    let mut repeated = update_with_every_text();
    repeated.push_simple_log(
      "Build",
      "#7 [builder 3/9] RUN cargo build --release\n".repeat(50_000),
    );
    for (update, large) in
      [(small, false), (noisy, true), (repeated, true)]
    {
      let (stored, yielded) =
        yields(store_update(update.clone())).await;
      let (document, _) = stored.unwrap();
      assert_eq!(yielded, large, "{}", update.logs.len());
      let sealed = SealedUpdate::from_document(document).unwrap();
      assert_eq!(sealed.target(), &update.target);
      assert_eq!(sealed.update.operation, update.operation);
      assert_eq!(sealed.update.operator, update.operator);
      let (read, yielded) = yields(sealed.open()).await;
      assert_eq!(yielded, large);
      assert_eq!(
        serde_json::to_value(&read).unwrap(),
        serde_json::to_value(&update).unwrap()
      );
    }
  }

  /// K10-1 on a real MongoDB: the document an Update is inserted as
  /// holds none of its texts in plaintext, and reads back opened.
  /// Written again (an execution's next stage) it is replaced as a
  /// whole, also over a document which still held texts in their own
  /// places.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn inserted_updates_are_sealed_on_mongodb() {
    crate::encryption::init_test_keys();
    let db =
      crate::helpers::index_use::live_database("sealed_updates")
        .await;
    let client =
      database::Client::from_database(db.clone()).await.unwrap();
    let raw_updates = client.updates.clone_with_type::<Document>();
    let mut update = update_with_every_text();
    update.id = String::new();
    let inserted = insert_update(&client.updates, update.clone())
      .await
      .unwrap();
    assert!(!inserted.id.is_empty());
    let id = ObjectId::parse_str(&inserted.id).unwrap();
    let raw = raw_updates
      .find_one(doc! { "_id": id })
      .await
      .unwrap()
      .unwrap();
    holds_none(&raw, &SECRETS);
    assert!(raw.contains_key(SEALED));
    update.id = inserted.id.clone();
    let read = read_update(raw).await.unwrap();
    assert_eq!(
      serde_json::to_value(&read).unwrap(),
      serde_json::to_value(&update).unwrap()
    );
    // The typed reader of the lists still reads it.
    let listed = client
      .updates
      .clone_with_type::<UpdateListFields>()
      .find_one(doc! { "_id": id })
      .await
      .unwrap()
      .unwrap();
    assert_eq!(
      listed.operation,
      Operation::Removed(String::from("UpdateRepo"))
    );

    // A document of before (its tomls and a log in their places),
    // rewritten by the next stage of its run.
    raw_updates
      .update_one(
        doc! { "_id": id },
        doc! {
          "$set": {
            "prev_toml": "stale = \"hunter2\"",
            "logs.0.stdout": "stale hunter2",
          },
        },
      )
      .await
      .unwrap();
    let mut next = update.clone();
    next.prev_toml = String::new();
    next.push_simple_log("Next", String::from("done"));
    let (document, _) = stored_update(next.clone()).unwrap();
    update_one_by_id(
      &client.updates,
      &next.id,
      rewrite(document),
      None,
    )
    .await
    .unwrap();
    let raw = raw_updates
      .find_one(doc! { "_id": id })
      .await
      .unwrap()
      .unwrap();
    holds_none(&raw, &SECRETS);
    assert!(!raw.contains_key("prev_toml"));
    let read = read_update(raw).await.unwrap();
    assert_eq!(
      serde_json::to_value(&read).unwrap(),
      serde_json::to_value(&next).unwrap()
    );

    // And without any text left: nothing sealed stays either.
    let bare = Update {
      id: next.id.clone(),
      ..Default::default()
    };
    let (document, _) = stored_update(bare).unwrap();
    update_one_by_id(
      &client.updates,
      &next.id,
      rewrite(document),
      None,
    )
    .await
    .unwrap();
    let raw = raw_updates
      .find_one(doc! { "_id": id })
      .await
      .unwrap()
      .unwrap();
    assert!(!raw.contains_key(SEALED));
    assert!(raw.get_array("logs").unwrap().is_empty());
    db.drop().await.unwrap();
  }

  /// A user without Write gets the Update, with none of its texts.
  #[test]
  fn hidden_texts_are_gone() {
    let mut update = update_with_every_text();
    let stored = update.clone();
    hide_texts(&mut update);
    let json = serde_json::to_string(&update).unwrap();
    for text in texts(&stored).filter(|text| !text.is_empty()) {
      let text = serde_json::to_string(text).unwrap();
      assert!(!json.contains(&text), "{text}");
    }
    assert!(!json.contains("hunter2"), "{json}");
    // What is empty says so, and the rest of the Update stays.
    assert_eq!(update.logs[0].stderr, "");
    assert_eq!(update.logs[0].stdout, HIDDEN_TEXT);
    assert_eq!(update.logs[1].command, HIDDEN_TEXT);
    assert_eq!(update.current_toml, HIDDEN_TEXT);
    assert_eq!(update.logs[1].stage, "Docker Run");
    assert_eq!(update.target, stored.target);
  }
}
