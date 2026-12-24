//! At-rest encryption of the secrets Tegu stores on the database,
//! under the configured `encryption_key`.
//!
//! Values are encrypted where they are written, and stay encrypted
//! in memory until code which needs the plaintext opens them.
//! Every encrypted value carries the id of its key, so on startup
//! ([init]) Core knows which key each value needs:
//!
//! - Plaintext values (stored before encryption, or written
//!   directly to the database) are encrypted.
//! - Values under a previous key (`last_encryption_key`, or a key
//!   which a rotation of Komodo 2.4 left beside the key file) are
//!   rotated to `encryption_key`.
//! - Values under any other key stop Core from starting,
//!   rather than leaving secrets it can't read.
//! - The texts of the Updates, which no sweep reads (the collection
//!   grows without bound), are brought under `encryption_key` in the
//!   background once Core is up ([spawn_update_pass]): the ones stored
//!   in their own places (Updates written before 2.4) are encrypted
//!   together as the writers store them, the ones under a previous key
//!   rewrapped.
//!
//! To change the key, for any key: set `last_encryption_key` to the
//! current key and `encryption_key` to the new one, and restart Core.
//! With a key file (`file:<path>`, the default): move the file to
//! another name, set `last_encryption_key` to it, and restart Core,
//! which generates a new key file.
//!
//! Komodo 2.4 could also rotate a key file at runtime. It kept the
//! previous key beside it, at `<path>.old`, and a rotation which was
//! interrupted can have left its new key at `<path>.next`. Core still
//! reads both as previous keys ([load_keys_beside]), and never
//! changes these files.

use std::{
  collections::BTreeSet,
  ffi::OsString,
  path::{Path, PathBuf},
  sync::{Arc, OnceLock},
  time::{Duration, Instant},
};

use anyhow::{Context as _, anyhow};
use database::{
  bson::Document,
  encryption::{
    Census, EncryptionKeys, FieldId, KeyId, SEALED_PREFIX, census,
    key_id, registry, sweep,
    updates::{UpdatesRewrap, seal_updates, updates_sealed_outside},
  },
  mungos::mongodb::Collection,
};
use mogh_encryption::Key;
use tracing::Level;
use zeroize::Zeroizing;

pub use database::encryption::fields::*;

use crate::{
  config::core_config, helpers::status::bad_request, state::db_client,
};

/// Set once, by [init].
static KEYS: OnceLock<Arc<EncryptionKeys>> = OnceLock::new();

/// The configured keys.
pub fn keys() -> Arc<EncryptionKeys> {
  KEYS
    .get()
    .unwrap_or_else(|| {
      error!(
        "FATAL: Encryption keys accessed before initialization | Ensure encryption::init() has been called before using encryption"
      );
      std::process::exit(1)
    })
    .clone()
}

/// Initializes the keys with a fixed test key, for unit
/// tests of code which seals / opens values.
#[cfg(test)]
pub fn init_test_keys() {
  KEYS.get_or_init(|| {
    Arc::new(EncryptionKeys::new(
      Key::from_bytes(&mut [7u8; 32]),
      Vec::new(),
    ))
  });
}

/// Encrypts the value of the field on the document with `doc_key`.
/// Empty values stay empty.
///
/// A value which already looks encrypted (it starts with `enc:v1:`)
/// is refused as a bad request (`400`), naming the field: the values
/// sealed here come from requests (eg. an
/// alerter's address), and one in that form was copied from an
/// encrypted field (eg. one which failed to decrypt), it is no
/// plaintext to store.
pub fn seal(
  plaintext: &str,
  field: FieldId,
  doc_key: &str,
) -> anyhow::Result<String> {
  if database::encryption::is_sealed(plaintext) {
    return Err(bad_request(format!(
      "{field} looks like an already encrypted value (it starts with '{SEALED_PREFIX}'), which can't be stored. Enter the plaintext value."
    )));
  }
  keys()
    .seal(plaintext, &field.aad(doc_key))
    .with_context(|| {
      format!("Failed to encrypt {}.{}", field.entity, field.path)
    })
}

/// Decrypts the value of the field on the document with `doc_key`.
/// Values which aren't encrypted are returned as they are.
pub fn open(
  stored: &str,
  field: FieldId,
  doc_key: &str,
) -> anyhow::Result<Zeroizing<String>> {
  keys().open(stored, &field.aad(doc_key)).with_context(|| {
    format!("Failed to decrypt {}.{}", field.entity, field.path)
  })
}

/// Loads the encryption keys, and brings every encrypted
/// field on the database under the current key.
/// Must run after the database is initialized and
/// before anything reads or writes encrypted values.
pub async fn init() -> anyhow::Result<()> {
  let db = db_client();
  let fields = registry();
  let found = census(db, &fields)
    .await
    .context("Failed to scan the database for encrypted values")?;
  let sealed = found.sealed_kids();

  let config = core_config();
  let last = configured_last_key().and_then(|key| match key {
    Ok(key) => Some(key),
    Err(e) => {
      warn!("Ignoring 'last_encryption_key' | {e:#}");
      None
    }
  });
  let last_id = last.as_ref().map(key_id);

  let key_file = key_file(&config.encryption_key);
  let beside = key_file.map(load_keys_beside).unwrap_or_default();
  let beside_ids = beside
    .iter()
    .map(|(path, key)| (key_id(key), path.clone()))
    .collect::<Vec<_>>();

  let previous = last
    .into_iter()
    .chain(beside.into_iter().map(|(_, key)| key))
    .collect::<Vec<_>>();
  let previous_ids = previous.iter().map(key_id).collect::<Vec<_>>();
  // The Updates are no field of the census (no sweep reads them),
  // but a key file generated while they hold texts under another key
  // would leave them unreadable too. Only asked when it would be
  // generated.
  let updates_sealed = match key_file {
    Some(path) if !path.exists() => {
      updates_sealed_outside(&updates_collection(), &previous_ids)
        .await
        .context("Failed to check the Updates for encrypted texts")?
    }
    _ => false,
  };
  let current = load_current_key(
    &config.encryption_key,
    &found,
    &previous_ids,
    updates_sealed,
  )?;
  let current_id = key_id(&current);
  if last_id == Some(current_id) {
    warn!(
      "'last_encryption_key' is the same key as 'encryption_key' (id {current_id}), ignoring it"
    );
  }

  let keys = EncryptionKeys::new(current, previous);
  let unknown = sealed
    .iter()
    .filter(|kid| !keys.knows(**kid))
    .map(|kid| format!("{kid} ({})", found.describe(*kid)))
    .collect::<Vec<_>>();
  if !unknown.is_empty() {
    let previous = match keys.previous_ids().as_slice() {
      [] => String::from("none"),
      ids => ids
        .iter()
        .map(KeyId::to_string)
        .collect::<Vec<_>>()
        .join(", "),
    };
    return Err(anyhow!(
      "The database holds values encrypted with unknown key id(s): {}. \
      The configured 'encryption_key' has id {current_id}, the previous keys \
      ('last_encryption_key', and the keys Komodo 2.4 left beside the key file): {previous}. \
      Configure the matching key as 'encryption_key' or 'last_encryption_key'.",
      unknown.join(", ")
    ));
  }

  info!("Encryption key id: {current_id}");
  let keys = KEYS.get_or_init(|| Arc::new(keys)).clone();

  let report = sweep(db, &fields, &keys).await.context(
    "Failed to bring encrypted values under the encryption key",
  )?;
  report.log_summary();

  let previous = last_id
    .map(|id| (id, String::from("'last_encryption_key'")))
    .into_iter()
    .chain(
      beside_ids
        .into_iter()
        .map(|(id, path)| (id, format!("the key file {path:?}"))),
    )
    .filter(|(id, _)| *id != current_id)
    .collect::<Vec<_>>();
  if !previous.is_empty() {
    let after = census(db, &fields).await.context(
      "Failed to scan the database for encrypted values after the sweep",
    )?;
    for (id, place) in previous {
      match previous_key_line(&after, id, &place) {
        (Level::WARN, line) => warn!("{line}"),
        (_, line) => info!("{line}"),
      }
    }
  }

  Ok(())
}

/// Whether values remain under the previous key `id`, which `place`
/// holds, and so whether Tegu still needs it: the line to log. No
/// longer needed doesn't mean worthless: what this version doesn't
/// read (the old collections of removed features, a database backup
/// of before the change) keeps its values under that key.
fn previous_key_line(
  census: &Census,
  id: KeyId,
  place: &str,
) -> (Level, String) {
  match census.count_for(id) {
    0 => (
      Level::INFO,
      format!(
        "Nothing Tegu still uses needs the previous encryption key in {place} (id {id}), \
        once the texts of the Updates are re-encrypted in the background (logged when done). \
        Keep a copy of it somewhere safe all the same: going back to Komodo 2.4, or restoring \
        a database backup from before the key was changed, needs it."
      ),
    ),
    count => (
      Level::WARN,
      format!(
        "{count} values remain encrypted with the previous encryption key in {place} (id {id}): {}. \
        Keep it there, they are rotated on the next startup.",
        census.describe(id)
      ),
    ),
  }
}

/// The configured `last_encryption_key`, if one is set.
fn configured_last_key() -> Option<anyhow::Result<Key>> {
  core_config()
    .last_encryption_key
    .as_deref()
    .filter(|spec| !spec.trim().is_empty())
    .map(load_key)
}

/// A key given as `file:/path/to/key`, or the key itself
/// (base64url or base64, see [Key::decode]).
fn load_key(spec: &str) -> anyhow::Result<Key> {
  match spec.trim().strip_prefix("file:") {
    Some(path) => read_key_file(Path::new(path.trim())),
    None => Key::decode(spec),
  }
}

/// [Key::read_file]: read into a buffer which is wiped, errors name
/// the path ("Failed to read key file ..." / "Invalid key in key
/// file ..."), never the contents, and keep the [std::io::Error] of
/// a failed read.
fn read_key_file(path: &Path) -> anyhow::Result<Key> {
  Key::read_file(path)
}

/// Writes the key to a new file at `path` (0600), never over an
/// existing one: anything at the path is an error of kind
/// [AlreadyExists](std::io::ErrorKind::AlreadyExists)
/// ([is_already_exists]), and left as it is. The file appears whole
/// or not at all (`mogh_secret_file::write_new`: a temp file hard
/// linked into place), and the directory is synced. An error can be
/// returned after the file is in place (the directory sync failed).
fn write_key_file(path: &Path, key: &Key) -> anyhow::Result<()> {
  mogh_secret_file::write_new(path, key.to_base64url().as_bytes())
    .with_context(|| format!("Failed to write key file {path:?}"))
}

/// Whether `e` is [write_key_file] finding something at the path.
fn is_already_exists(e: &anyhow::Error) -> bool {
  e.downcast_ref::<std::io::Error>()
    .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
}

/// The path of a key given as `file:<path>`, if it is.
fn key_file(spec: &str) -> Option<&Path> {
  let path = spec.trim().strip_prefix("file:")?.trim();
  (!path.is_empty()).then(|| Path::new(path))
}

/// The keys a rotation of Komodo 2.4 left beside the key file, by
/// their path: the key it rotated from (`<key file>.old`), and the one
/// it rotated to when it was interrupted (`<key file>.next`), which
/// values can be under already. One which can't be read is ignored
/// with a warning: if values need it, they are reported as under an
/// unknown key.
fn load_keys_beside(key_file: &Path) -> Vec<(PathBuf, Key)> {
  [".old", ".next"]
    .into_iter()
    .map(|suffix| {
      let mut path = OsString::from(key_file.as_os_str());
      path.push(suffix);
      PathBuf::from(path)
    })
    .filter(|path| path.exists())
    .filter_map(|path| match read_key_file(&path) {
      Ok(key) => Some((path, key)),
      Err(e) => {
        warn!("Ignoring a previous encryption key | {e:#}");
        None
      }
    })
    .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum CurrentKeyPlan {
  Load,
  Generate,
  Refuse,
}

/// A missing key file is only generated when nothing on the
/// database needs a key other than a previous one: neither a value
/// of the census (`sealed`) nor an Update text (`updates_sealed`:
/// one is encrypted under a key which is not `previous`). Otherwise
/// the key was lost (or the path is wrong), and a new one would leave
/// those values unreadable for good.
fn plan_current_key(
  file_exists: bool,
  sealed: &BTreeSet<KeyId>,
  previous: &[KeyId],
  updates_sealed: bool,
) -> CurrentKeyPlan {
  if file_exists {
    CurrentKeyPlan::Load
  } else if !updates_sealed
    && sealed.iter().all(|kid| previous.contains(kid))
  {
    CurrentKeyPlan::Generate
  } else {
    CurrentKeyPlan::Refuse
  }
}

fn load_current_key(
  spec: &str,
  census: &Census,
  previous: &[KeyId],
  updates_sealed: bool,
) -> anyhow::Result<Key> {
  let spec = spec.trim();
  if spec.is_empty() {
    return Err(anyhow!("'encryption_key' must not be empty"));
  }
  let Some(path) = spec.strip_prefix("file:") else {
    return Key::decode(spec).context(
      "Invalid 'encryption_key' (generate a key with 'openssl rand -base64 32')",
    );
  };
  let path = path.trim();
  if path.is_empty() {
    return Err(anyhow!(
      "'encryption_key' file path must not be empty"
    ));
  }
  let path = Path::new(path);
  let sealed = census.sealed_kids();
  match plan_current_key(
    path.exists(),
    &sealed,
    previous,
    updates_sealed,
  ) {
    CurrentKeyPlan::Load => read_key_file(path),
    CurrentKeyPlan::Generate => {
      let (key, generated) = generate_key_file(path)?;
      if generated {
        warn!(
          "Generated a new encryption key at {path:?} (id {}). \
          Back it up separately from the database backups: \
          the encrypted values can't be recovered without it.",
          key_id(&key)
        );
      } else {
        info!(
          "The encryption key file {path:?} was created by another \
          process while Core started (id {}), using its key",
          key_id(&key)
        );
      }
      Ok(key)
    }
    CurrentKeyPlan::Refuse => {
      let mut held = sealed
        .iter()
        .filter(|kid| !previous.contains(kid))
        .map(|kid| format!("{kid} ({})", census.describe(*kid)))
        .collect::<Vec<_>>();
      if updates_sealed {
        held.push(String::from(
          "the texts of Updates (their tomls and logs)",
        ));
      }
      let held = held.join(", ");
      Err(anyhow!(
        "The 'encryption_key' file {path:?} does not exist, but the database \
        holds values encrypted with keys which are not configured: {held}. \
        Refusing to generate a new key, which couldn't decrypt them. \
        Restore the key file, or configure the key as 'encryption_key'."
      ))
    }
  }
}

/// Generates the key file at `path`, which was missing. Another
/// process (eg. a new container starting next to the old one) may
/// create it at the same time: then its key is taken,
/// never written over (a key another process may already seal with).
/// Returns the key, and whether this generated it.
fn generate_key_file(path: &Path) -> anyhow::Result<(Key, bool)> {
  let key = Key::try_generate()
    .context("Failed to generate encryption key")?;
  match write_key_file(path, &key) {
    Ok(()) => Ok((key, true)),
    Err(e) if is_already_exists(&e) => {
      read_key_file(path).map(|key| (key, false))
    }
    Err(e) => Err(e),
  }
}

// =================
// = UPDATE TEXTS
// =================

/// The Updates as raw documents, for the passes over their texts.
fn updates_collection() -> Collection<Document> {
  db_client().updates.clone_with_type()
}

/// How many Updates a pass reads at once. Small: an Update can hold
/// megabytes of logs.
const UPDATE_BATCH: usize = 32;

/// How often a running pass over the Updates logs its progress.
const UPDATE_PROGRESS_INTERVAL: Duration = Duration::from_secs(30);

/// The ids of the previous keys which Updates may be encrypted
/// with, for the logs.
fn ids_list(kids: &[KeyId]) -> String {
  kids
    .iter()
    .map(KeyId::to_string)
    .collect::<Vec<_>>()
    .join(", ")
}

/// Brings the Update texts sealed under one of `kids` under the
/// current key of `keys`, and in the same pass encrypts the ones stored
/// in their own places (in plaintext), each Update's together (see
/// [database::encryption::updates]). Says so when it finds the first
/// plaintext, then its progress every [UPDATE_PROGRESS_INTERVAL].
async fn seal_update_texts(
  keys: &EncryptionKeys,
  kids: &[KeyId],
) -> anyhow::Result<UpdatesRewrap> {
  let current = keys.current_id();
  let mut announced = false;
  let mut logged = Instant::now();
  seal_updates(
    &updates_collection(),
    keys,
    kids,
    UPDATE_BATCH,
    |report| {
      if !announced && report.sealed > 0 {
        announced = true;
        logged = Instant::now();
        info!(
          "Some Update texts are stored in plaintext (Updates from before v2.4, or a note which a restore or an interrupted run added): encrypting them with key id {current}, in the background"
        );
      } else if logged.elapsed() >= UPDATE_PROGRESS_INTERVAL {
        logged = Instant::now();
        info!(
          "Encrypting the Updates | {} plaintext texts encrypted and the texts of {} Updates re-encrypted so far, of {} Updates",
          report.sealed,
          report.rewrapped_total(),
          report.documents
        );
      }
    },
  )
  .await
}

/// Once Core is up, in the background: brings the stored texts of
/// the Updates under the current key, each Update's encrypted
/// together as the writers store them. The ones in plaintext are
/// encrypted (the Updates written before 2.4, also ones a restored
/// backup brought back, and the logs which the startup cleanup and
/// `core restore` push), and the ones still under a previous key
/// (`last_encryption_key`, a key beside the key file) are rewrapped.
/// Reads take them as they are meanwhile: plaintext as stored, the
/// others through the key they name.
///
/// Nothing records which Updates are done: each start scans them
/// once on the database, and with nothing left to do that is all it
/// does. So a database restored from a backup of before 2.4 is
/// encrypted like one upgraded from it. Logs what it finds, its
/// progress, and when it is done; an error stops it until the next
/// startup, which goes on where it stopped.
pub fn spawn_update_pass() {
  tokio::spawn(async move {
    let keys = self::keys();
    let previous = keys.previous_ids();
    let current = keys.current_id();
    if !previous.is_empty() {
      info!(
        "Re-encrypting the texts of the Updates encrypted with previous key id(s) {} with key id {current}, in the background",
        ids_list(&previous)
      );
    }
    match seal_update_texts(&keys, &previous).await {
      Ok(report) => {
        for (level, line) in update_pass_summary(&report, &previous) {
          match level {
            Level::WARN => warn!("{line}"),
            Level::INFO => info!("{line}"),
            _ => debug!("{line}"),
          }
        }
      }
      Err(e) => warn!(
        "Encrypting the texts of the Updates in the background stopped, it goes on at the next startup | {e:#}"
      ),
    }
  });
}

/// What an operator can do about Updates the database refused to
/// write ([UpdatesRewrap::refused]). No request deletes Updates, so:
/// on the database, or by the prune of `keep_updates_for_days`, which
/// deletes every finished Update older than that, not only these.
const REFUSED_UPDATES_WAY_OUT: &str = "Delete them on the database \
  (eg. in mongosh: db.Update.deleteOne({ _id: ObjectId(\"<id>\") })), or let \
  'keep_updates_for_days' prune them (it deletes every finished Update older than \
  that many days for good, not only these)";

/// The outcome of a background pass over the Updates
/// ([spawn_update_pass]), as the lines to log: what was rewrapped
/// from the `previous` keys (when there are any; never "done" while
/// an Update the database refused still needs one of them), what was
/// encrypted from plaintext, and the Updates left as they are.
fn update_pass_summary(
  report: &UpdatesRewrap,
  previous: &[KeyId],
) -> Vec<(Level, String)> {
  let mut lines = Vec::new();
  if !previous.is_empty() {
    lines.push(match report.rewrapped_total() {
      _ if report.refused_holding_previous > 0 => (
        Level::WARN,
        format!(
          "Re-encrypting the Updates is not done: {} Update(s) which the database refused to write still hold texts encrypted with previous key id(s) {} (named below). Keep the previous key(s) until those Updates are gone",
          report.refused_holding_previous,
          ids_list(previous)
        ),
      ),
      0 => (
        Level::INFO,
        format!(
          "Re-encrypting the Updates done: no Update text is encrypted with previous key id(s) {}",
          ids_list(previous)
        ),
      ),
      rewrapped => (
        Level::INFO,
        format!(
          "Re-encrypting the Updates done: the texts of {rewrapped} Updates re-encrypted ({})",
          UpdatesRewrap::describe(&report.rewrapped)
        ),
      ),
    });
  }
  if report.failed_total() > 0 || report.malformed > 0 {
    lines.push((
      Level::WARN,
      format!(
        "The texts of {} Updates failed to decrypt with the key their id names ({}), of {} they are malformed: left as they are, their texts don't show",
        report.failed_total(),
        UpdatesRewrap::describe(&report.failed),
        report.malformed
      ),
    ));
  }
  match report.sealed {
    0 => lines.push((
      Level::DEBUG,
      String::from("No Update text is stored in plaintext"),
    )),
    sealed => lines.push((
      Level::INFO,
      format!(
        "Encrypting the Updates done: {sealed} texts which were stored in plaintext are encrypted"
      ),
    )),
  }
  if report.refused > 0 {
    lines.push((
      Level::WARN,
      format!(
        "{} Update(s) were refused by the database and keep their texts as they are (in plaintext, or encrypted with a previous key): {}. {REFUSED_UPDATES_WAY_OUT}",
        report.refused,
        report.describe_refused()
      ),
    ));
  }
  lines
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::PermissionsExt as _;

  use database::encryption::FieldCensus;

  use super::*;

  fn kid(key: &Key) -> KeyId {
    key_id(key)
  }

  fn key(byte: u8) -> Key {
    Key::from_bytes(&mut [byte; 32])
  }

  /// What the background pass over the Updates logs when it is done:
  /// nothing above debug when there was nothing to do, what it
  /// encrypted and re-encrypted, and a warning for what it had to
  /// leave.
  #[test]
  fn the_update_pass_says_what_it_did() {
    use database::mungos::mongodb::bson::oid::ObjectId;

    let old = kid(&Key::generate());
    // Nothing in plaintext, no previous keys: quiet.
    let lines = update_pass_summary(&UpdatesRewrap::default(), &[]);
    assert_eq!(
      lines,
      [(
        Level::DEBUG,
        String::from("No Update text is stored in plaintext")
      )]
    );
    // With a previous key, the rewrap part always reports.
    let lines =
      update_pass_summary(&UpdatesRewrap::default(), &[old]);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].0, Level::INFO);
    assert!(
      lines[0]
        .1
        .contains("no Update text is encrypted with previous"),
      "{}",
      lines[0].1
    );
    assert_eq!(lines[1].0, Level::DEBUG);

    // The history of before 2.4, encrypted.
    let lines = update_pass_summary(
      &UpdatesRewrap {
        documents: 40,
        sealed: 120,
        ..Default::default()
      },
      &[],
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].0, Level::INFO);
    assert_eq!(
      lines[0].1,
      "Encrypting the Updates done: 120 texts which were stored in plaintext are encrypted"
    );
    // Both kinds, and texts which don't open.
    let ids = (0..3).map(|_| ObjectId::new()).collect::<Vec<_>>();
    let lines = update_pass_summary(
      &UpdatesRewrap {
        documents: 50,
        rewrapped: [(old, 7)].into(),
        failed: [(old, 1)].into(),
        sealed: 9,
        ..Default::default()
      },
      &[old],
    );
    let levels =
      lines.iter().map(|(level, _)| *level).collect::<Vec<_>>();
    assert_eq!(levels, [Level::INFO, Level::WARN, Level::INFO]);
    assert!(
      lines[0].1.contains("the texts of 7 Updates re-encrypted"),
      "{}",
      lines[0].1
    );
    assert!(
      lines[1].1.starts_with("The texts of 1 Updates failed"),
      "{}",
      lines[1].1
    );
    assert!(lines[2].1.contains("9 texts"));

    // Updates the database refused: named with their codes and what
    // to do, and the rewrap is not "done" while one of them holds a
    // text under the previous key (which may only go once it is).
    let refused = refused_report(&ids[..2], 1);
    let lines = update_pass_summary(&refused, &[old]);
    let levels =
      lines.iter().map(|(level, _)| *level).collect::<Vec<_>>();
    assert_eq!(levels, [Level::WARN, Level::INFO, Level::WARN]);
    assert!(
      lines[0]
        .1
        .starts_with("Re-encrypting the Updates is not done"),
      "{}",
      lines[0].1
    );
    assert!(lines[0].1.contains(&old.to_string()), "{}", lines[0].1);
    let named = &lines[2].1;
    assert!(named.starts_with("2 Update(s) were refused"), "{named}");
    for id in &ids[..2] {
      assert!(
        named.contains(&format!(
          "{} (BSONObjectTooLarge 10334)",
          id.to_hex()
        )),
        "{named}"
      );
    }
    assert!(named.contains("deleteOne"), "{named}");
    // The prune has no exceptions: who sets it for these must know.
    assert!(
      named.ends_with(
        "let 'keep_updates_for_days' prune them (it deletes every finished Update older than that many days for good, not only these)"
      ),
      "{named}"
    );
    // Refused in plaintext only: the previous key isn't held back.
    let lines =
      update_pass_summary(&refused_report(&ids[..1], 0), &[old]);
    assert_eq!(lines[0].0, Level::INFO);
    assert!(lines[0].1.contains("done"), "{}", lines[0].1);
  }

  /// A pass's report with `ids` refused by the database, of which the
  /// first `holding` still hold texts under a previous key.
  fn refused_report(
    ids: &[database::mungos::mongodb::bson::oid::ObjectId],
    holding: usize,
  ) -> UpdatesRewrap {
    use database::encryption::updates::RefusedUpdate;
    UpdatesRewrap {
      documents: ids.len() as u64,
      sealed: 3,
      refused: ids.len() as u64,
      refused_holding_previous: holding as u64,
      refused_updates: ids
        .iter()
        .enumerate()
        .map(|(index, id)| RefusedUpdate {
          id: *id,
          code: 10334,
          code_name: String::from("BSONObjectTooLarge"),
          holds_previous: index < holding,
        })
        .collect(),
      ..Default::default()
    }
  }

  #[test]
  fn current_key_is_only_generated_when_nothing_needs_another() {
    let a = Key::generate();
    let b = Key::generate();
    let c = Key::generate();
    let none = BTreeSet::new();
    let under_a = BTreeSet::from([kid(&a)]);
    let under_a_b = BTreeSet::from([kid(&a), kid(&b)]);

    assert_eq!(
      plan_current_key(true, &under_a, &[], false),
      CurrentKeyPlan::Load
    );
    assert_eq!(
      plan_current_key(true, &none, &[], true),
      CurrentKeyPlan::Load
    );
    // Fresh install.
    assert_eq!(
      plan_current_key(false, &none, &[], false),
      CurrentKeyPlan::Generate
    );
    // Rotation: the old key file was moved to 'last_encryption_key'
    // (the Updates' texts are under it too, or plaintext).
    assert_eq!(
      plan_current_key(false, &under_a, &[kid(&a)], false),
      CurrentKeyPlan::Generate
    );
    // Several previous keys: every sealed kid is one of them.
    assert_eq!(
      plan_current_key(false, &under_a_b, &[kid(&b), kid(&a)], false),
      CurrentKeyPlan::Generate
    );
    // Lost key file.
    assert_eq!(
      plan_current_key(false, &under_a, &[], false),
      CurrentKeyPlan::Refuse
    );
    assert_eq!(
      plan_current_key(false, &under_a, &[kid(&b)], false),
      CurrentKeyPlan::Refuse
    );
    // One sealed kid is not a previous key.
    assert_eq!(
      plan_current_key(false, &under_a_b, &[kid(&a), kid(&c)], false),
      CurrentKeyPlan::Refuse
    );
    // Only Updates hold texts under a key which is not a previous
    // one (eg. every other value was removed): lost too (D-K1).
    assert_eq!(
      plan_current_key(false, &none, &[], true),
      CurrentKeyPlan::Refuse
    );
    assert_eq!(
      plan_current_key(false, &under_a, &[kid(&a)], true),
      CurrentKeyPlan::Refuse
    );
  }

  /// A directory of its own for a test, removed when it is dropped.
  struct Scratch(PathBuf);

  impl Scratch {
    fn new() -> Scratch {
      let dir = std::env::temp_dir().join(format!(
        "tegu-encryption-test-{}",
        uuid::Uuid::new_v4()
      ));
      std::fs::create_dir_all(&dir).unwrap();
      Scratch(dir)
    }

    /// Writes a key file named `name`.
    fn write(&self, name: &str, byte: u8) -> PathBuf {
      let path = self.0.join(name);
      write_key_file(&path, &key(byte)).unwrap();
      path
    }
  }

  impl Drop for Scratch {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.0);
    }
  }

  /// Key files are read with [Key::read_file]: base64url or base64,
  /// a trailing newline is fine, and errors name the file, never
  /// its contents.
  #[test]
  fn key_files_are_read_without_showing_their_contents() {
    let scratch = Scratch::new();
    let path = scratch.0.join("standard.key");
    let standard =
      key(0xfb).to_base64url().replace('-', "+").replace('_', "/");
    std::fs::write(&path, format!("{standard}\n")).unwrap();
    assert_eq!(kid(&read_key_file(&path).unwrap()), kid(&key(0xfb)));

    let short = scratch.0.join("short.key");
    std::fs::write(&short, "c2hvcnQga2V5\n").unwrap();
    let e = format!("{:#}", read_key_file(&short).unwrap_err());
    assert!(e.contains("Invalid key in key file"), "{e}");
    assert!(e.contains("short.key"), "{e}");
    assert!(!e.contains("c2hvcnQga2V5"), "{e}");
    assert!(load_key(&format!(" file:{}", short.display())).is_err());

    let missing = scratch.0.join("missing.key");
    let e = read_key_file(&missing).unwrap_err();
    assert_eq!(
      e.downcast_ref::<std::io::Error>().unwrap().kind(),
      std::io::ErrorKind::NotFound
    );
  }

  /// A key file another process created while Core started (eg. a
  /// new container next to the old one) is taken, never written
  /// over: that process may seal with its key.
  #[test]
  fn a_key_file_created_meanwhile_is_taken_not_replaced() {
    let scratch = Scratch::new();
    let path = scratch.0.join("generated.key");
    let (generated, created) = generate_key_file(&path).unwrap();
    assert!(created);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(kid(&read_key_file(&path).unwrap()), kid(&generated));
    // Created by another process between the look and the write.
    let (taken, created) = generate_key_file(&path).unwrap();
    assert!(!created);
    assert_eq!(kid(&taken), kid(&generated));
    assert_eq!(kid(&read_key_file(&path).unwrap()), kid(&generated));
  }

  #[test]
  fn key_files_from_spec() {
    assert_eq!(
      key_file(" file: /config/keys/encryption.key "),
      Some(Path::new("/config/keys/encryption.key"))
    );
    assert!(key_file("file:").is_none());
    assert!(key_file("file:  ").is_none());
    assert!(key_file(&key(1).to_base64url()).is_none());
  }

  /// The keys a rotation of Komodo 2.4 left beside the key file open
  /// what is still under them, whatever step it was interrupted at:
  /// both are previous keys, and no file changes. One which can't be
  /// read is ignored.
  #[test]
  fn keys_beside_the_key_file_are_previous_keys() {
    let scratch = Scratch::new();
    let current = scratch.write("encryption.key", 1);
    assert!(load_keys_beside(&current).is_empty());

    let aad = "komodo:Alerter.config.endpoint.params.url:a";
    let under = |byte| {
      EncryptionKeys::new(key(byte), Vec::new())
        .seal("address", aad)
        .unwrap()
    };
    let old = scratch.write("encryption.key.old", 2);
    let next = scratch.write("encryption.key.next", 3);
    let beside = load_keys_beside(&current);
    assert_eq!(
      beside
        .iter()
        .map(|(path, key)| (path.clone(), kid(key)))
        .collect::<Vec<_>>(),
      [(old.clone(), kid(&key(2))), (next.clone(), kid(&key(3)))]
    );
    let keys = EncryptionKeys::new(
      read_key_file(&current).unwrap(),
      beside.into_iter().map(|(_, key)| key).collect(),
    );
    for byte in [1, 2, 3] {
      let moved = keys.rewrap(&under(byte), aad).unwrap();
      let only_current = EncryptionKeys::new(key(1), Vec::new());
      assert_eq!(
        only_current.open(&moved, aad).unwrap().as_str(),
        "address"
      );
    }
    for (path, byte) in [(&current, 1), (&old, 2), (&next, 3)] {
      assert_eq!(kid(&read_key_file(path).unwrap()), kid(&key(byte)));
    }

    std::fs::write(&next, "no key").unwrap();
    let beside = load_keys_beside(&current);
    assert_eq!(beside.len(), 1);
    assert_eq!(beside[0].0, old);
  }

  /// What the startup says about a previous key: never that it can go
  /// for good, since the old collections and earlier backups keep
  /// their values under it.
  #[test]
  fn a_previous_key_is_worth_keeping() {
    let old = kid(&key(1));
    let census = |count| Census {
      by_field: vec![FieldCensus {
        field: ALERTER_ENDPOINT_URL,
        plaintext: 0,
        by_kid: [(old, count)].into(),
        malformed: Vec::new(),
      }],
    };
    let (level, line) =
      previous_key_line(&census(0), old, "'last_encryption_key'");
    assert_eq!(level, Level::INFO);
    assert!(line.contains(&old.to_string()), "{line}");
    assert!(line.contains("Keep a copy of it"), "{line}");
    assert!(line.contains("going back to Komodo 2.4"), "{line}");
    assert!(line.contains("database backup"), "{line}");
    assert!(!line.contains("remove"), "{line}");

    let (level, line) =
      previous_key_line(&census(2), old, "'last_encryption_key'");
    assert_eq!(level, Level::WARN);
    assert!(line.starts_with("2 values remain"), "{line}");
    assert!(
      line.contains("Alerter.config.endpoint.params.url: 2"),
      "{line}"
    );
  }

  /// A value in the encrypted form sent to be stored is a bad
  /// request (`400`, not a hidden `500`), naming the field, without
  /// echoing the value.
  #[test]
  fn sealing_an_encrypted_looking_value_is_a_bad_request() {
    use crate::helpers::status::marked_status;
    init_test_keys();
    let value = "enc:v1:0123456789abcdef:AA:AA:AA:AA";
    let e = seal(value, ALERTER_ENDPOINT_URL, "id").unwrap_err();
    let message = format!("{e:#}");
    assert!(
      message.contains("Alerter.config.endpoint.params.url"),
      "{message}"
    );
    assert!(message.contains("already encrypted value"), "{message}");
    assert!(!message.contains("0123456789abcdef"), "{message}");
    assert_eq!(
      marked_status(e.context("Failed to update Alerter").into())
        .status,
      mogh_error::StatusCode::BAD_REQUEST
    );
  }
}
