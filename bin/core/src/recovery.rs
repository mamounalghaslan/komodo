//! The recovery commands of the `core` program, for whoever can run
//! it on the server: restore a backup, set an account's password,
//! switch off its two-factor login, disable it. They work on the
//! database Core is configured with and don't start Core: no server
//! connections, no jobs, no web server.

use std::{
  collections::HashMap,
  io::{BufRead as _, IsTerminal as _, Read as _, Write as _},
  path::{Path, PathBuf},
  sync::Mutex,
};

use anyhow::{Context as _, anyhow};
use database::{
  mungos::mongodb::{
    Database,
    bson::{Bson, Document, doc, to_document},
  },
  utils::{self, RestoredBackup},
};
use futures_util::TryStreamExt as _;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use tegu_client::entities::{
  Operation,
  config::DatabaseConfig,
  logger::LOG_APP,
  update::{Log, UpdateStatus},
};
use tokio::signal::unix::{SignalKind, signal};

use crate::{
  auth::accounts::{Account, LogIn, who_can_log_in},
  config::{
    backup_settings_note, core_config, log_unknown_config_keys,
  },
  startup,
};

/// The `core` command line. Without a command, Core runs.
#[derive(clap::Parser)]
#[command(name = "core", about = "Tegu Core", version)]
pub struct Cli {
  #[command(subcommand)]
  pub command: Option<Command>,
}

#[derive(clap::Subcommand)]
pub enum Command {
  /// Restore a backup into an empty database
  Restore {
    /// The name of the database to restore into. It must be empty
    #[arg(long, value_name = "DB NAME")]
    into: String,
    /// The backup to restore, in the backups folder or as a full
    /// path. Default: the newest complete one
    #[arg(long, value_name = "PATH")]
    folder: Option<PathBuf>,
    /// The database to take the current server keys from. Default:
    /// the configured one
    #[arg(long, value_name = "DB NAME")]
    keys_from: Option<String>,
  },
  /// Set an account's password, logging it out everywhere
  SetPassword {
    username: String,
    /// Read the password from a pipe instead of asking for it
    #[arg(long)]
    stdin: bool,
  },
  /// Switch off an account's two-factor login
  #[command(name = "clear-2fa")]
  Clear2fa { username: String },
  /// Stop an account from logging in
  DisableUser { username: String },
}

/// Runs a recovery command, up to a signal to stop.
pub async fn run(command: Command) -> anyhow::Result<()> {
  let mut term = signal(SignalKind::terminate())?;
  let mut interrupt = signal(SignalKind::interrupt())?;
  let unfinished = match &command {
    Command::Restore { .. } => {
      " The restore is unfinished: run it again into another new database."
    }
    _ => "",
  };
  let (name, code) = tokio::select! {
    res = tokio::spawn(execute(command)) => return res?,
    _ = term.recv() => ("SIGTERM", 143),
    _ = interrupt.recv() => ("SIGINT", 130),
  };
  // A password prompt may be waiting with the echo turned off.
  restore_terminal();
  eprintln!("\nStopped by {name} before finishing.{unfinished}");
  // Not a return: the runtime would wait for the prompt's read.
  std::process::exit(code)
}

async fn execute(command: Command) -> anyhow::Result<()> {
  let config = core_config();
  mogh_logger::init(config.logging.with_app(LOG_APP))?;
  log_unknown_config_keys();
  if let Some(note) = backup_settings_note() {
    warn!("{note}");
  }
  // For a database connection with TLS.
  rustls::crypto::aws_lc_rs::default_provider()
    .install_default()
    .map_err(|e| {
      anyhow!("Failed to install default crypto provider | {e:?}")
    })?;

  match command {
    Command::Restore {
      into,
      folder,
      keys_from,
    } => {
      let restored = restore(
        &config.database,
        &config.backups_folder,
        &into,
        folder.as_deref(),
        keys_from.as_deref().unwrap_or(&config.database.db_name),
        &crate::backup::timezone(),
      )
      .await?;
      println!("Restored into the database '{into}'.");
      if !restored.by_hand.is_empty() {
        println!(
          "The current keys of these servers weren't found, so they have the ones of the backup: {}. If one shows \"Invalid Pubkey\" on its page once Core runs, its agent has another key by now: confirm that one there.",
          restored.by_hand.join(", ")
        );
      }
      println!(
        "{}",
        how_to_use(
          &into,
          &config.database.db_name,
          restored.before_v3
        )
      );
      restored.check()?;
    }
    Command::SetPassword { username, stdin } => {
      let password =
        tokio::task::spawn_blocking(move || read_password(stdin))
          .await??;
      set_password(&config.database, &username, &password).await?;
      println!("Password set for '{username}'.");
    }
    Command::Clear2fa { username } => {
      clear_2fa(&config.database, &username).await?;
      println!("Two-factor login switched off for '{username}'.");
    }
    Command::DisableUser { username } => {
      disable_user(&config.database, &username).await?;
      println!("'{username}' can't log in any more.");
    }
  }
  Ok(())
}

/// How to get Core to use the database `into`, with the one it is
/// `configured` with.
fn how_to_use(
  into: &str,
  configured: &str,
  before_v3: bool,
) -> String {
  let mut text = if into == configured {
    String::from(
      "Core is set to use this database already: only restart Core.",
    )
  } else {
    format!(
      "To use it, set 'database.db_name' (TEGU_DATABASE_DB_NAME) to '{into}', delete a line KOMODO_DATABASE_DB_NAME if there is one, and restart Core."
    )
  };
  if before_v3 {
    text.push_str(&format!(
      " Komodo 2.4 only reads KOMODO_DATABASE_DB_NAME: to go back to it with this database, set that one to '{into}' instead."
    ));
  }
  text
}

/// What the admin has to know of a restore.
#[derive(Debug)]
struct Restored {
  /// The names of the servers whose current key wasn't found. They
  /// keep the one of the backup, which their agent may have changed
  /// since: it is refused then, until its key is confirmed by hand.
  by_hand: Vec<String>,
  /// The database is of a version before 3.0: Core upgrades it when it
  /// starts on it, and Komodo 2.4 can use it.
  before_v3: bool,
  /// [RestoredBackup::missing]
  missing: Vec<String>,
  /// The servers couldn't be read, and none was restored: there was
  /// no key to take over.
  no_servers: bool,
}

impl Restored {
  /// An error when something is missing.
  fn check(&self) -> anyhow::Result<()> {
    if self.missing.is_empty() {
      return Ok(());
    }
    let but = if self.by_hand.is_empty() {
      ""
    } else {
      ", but for the servers named above"
    };
    let keys = if self.no_servers {
      String::new()
    } else {
      format!(" The current server keys were taken over{but}.")
    };
    Err(anyhow!(
      "The restore finished with errors.{keys} This is missing in the database:\n{}",
      self.missing.join("\n")
    ))
  }
}

/// Restores a backup of `backups_folder` into the empty database
/// `into`, with the server keys of the database `keys_from`, which is
/// only read. The backup folders are named in `timezone`. What can't
/// be read or written is left out, and the rest is finished.
async fn restore(
  database: &DatabaseConfig,
  backups_folder: &Path,
  into: &str,
  folder: Option<&Path>,
  keys_from: &str,
  timezone: &TimeZone,
) -> anyhow::Result<Restored> {
  let named = |db_name: &str| DatabaseConfig {
    db_name: db_name.to_string(),
    ..database.clone()
  };
  // Read before the restore: should `keys_from` be the database
  // restored into, it is empty now, not after.
  let (keys, warning) = current_keys(&named(keys_from)).await;
  if let Some(warning) = warning {
    warn!("{warning}");
  }
  let db = database::init(&named(into)).await?;
  let backup =
    utils::restore_into_empty(&db, backups_folder, folder).await?;
  // The restore is done by now, only the page would be wrong.
  if let Err(e) = finish_restored_backup(&db, &backup, timezone).await
  {
    warn!(
      "Failed to mark the restored backup as successful, Core will show it as failed | {e:#}"
    );
  }
  let missing = backup.missing;
  let by_hand =
    set_server_keys(&db, &keys).await.with_context(|| {
      let mut failed = String::from(
        "The backup is restored, but the current server keys weren't taken over",
      );
      if !missing.is_empty() {
        failed.push_str(". This is missing in the database too:\n");
        failed.push_str(&missing.join("\n"));
      }
      failed
    })?;
  let no_servers =
    missing.iter().any(|line| line.starts_with("[Server]: "))
      && db
        .collection::<Document>("Server")
        .find_one(Document::new())
        .await
        .context("Failed to query the restored servers")?
        .is_none();
  // The restore is done by now, only a sentence at its end would be
  // missing.
  let before_v3 = match startup::is_of_v3(&db).await {
    Ok(is_of_v3) => !is_of_v3,
    Err(e) => {
      warn!(
        "Failed to tell whether the restored database is from before 3.0 | {e:#}"
      );
      false
    }
  };
  Ok(Restored {
    by_hand,
    before_v3,
    missing,
    no_servers,
  })
}

/// How long a backup may take from its Update to its folder, which
/// is the next thing it makes.
const BACKUP_START_LIMIT: SignedDuration =
  SignedDuration::from_mins(1);

/// A backup holds its own Update as it was at that moment: in
/// progress. The next start of Core would close it as failed. That is
/// right for any other Update in progress, and for the own one of a
/// backup which isn't whole or wasn't restored whole.
async fn finish_restored_backup(
  db: &Database,
  backup: &RestoredBackup,
  timezone: &TimeZone,
) -> anyhow::Result<()> {
  // The one before an upgrade has another name, and no Update of its
  // own. It may hold that of an earlier backup which was interrupted.
  let Some(folder_date) = backup.folder.dated() else {
    return Ok(());
  };
  if !backup.whole || !backup.missing.is_empty() {
    return Ok(());
  }
  let updates = db.collection::<Document>("Update");
  let running: Vec<Document> = updates
    .find(doc! {
      "operation": Operation::BackupCoreDatabase.as_ref(),
      "status": UpdateStatus::InProgress.as_ref(),
    })
    .projection(doc! { "start_ts": 1 })
    .await?
    .try_collect()
    .await?;
  let own = running
    .iter()
    .filter_map(|update| {
      Some((update.get("_id")?, update.get_i64("start_ts").ok()?))
    })
    .filter(|(_, start_ts)| {
      // The name of the folder has no fractions of a second.
      Timestamp::from_second(start_ts.div_euclid(1000)).is_ok_and(
        |started| {
          let started = timezone.to_datetime(started);
          let after = folder_date.duration_since(started);
          (SignedDuration::ZERO..=BACKUP_START_LIMIT).contains(&after)
        },
      )
    })
    .max_by_key(|(_, start_ts)| *start_ts);
  let Some((id, start_ts)) = own else {
    return Ok(());
  };
  let log = to_document(&Log::simple(
    "Restore",
    String::from("This database was restored from this backup."),
  ))?;
  updates
    .update_one(
      doc! { "_id": id },
      doc! {
        "$set": {
          "status": UpdateStatus::Complete.as_ref(),
          "success": true,
          // The backup doesn't tell when it ended. Without an end,
          // the UI shows it as ongoing.
          "end_ts": start_ts,
        },
        "$push": { "logs": log },
      },
    )
    .await?;
  Ok(())
}

/// The current server keys of `database`, and what to warn about
/// when there are none to take.
async fn current_keys(
  database: &DatabaseConfig,
) -> (HashMap<String, Document>, Option<String>) {
  match server_keys(database).await {
    Ok((0, keys)) => (
      keys,
      // A mistyped name reads as an empty database.
      Some(format!(
        "Database '{}' holds no servers to take keys from",
        database.db_name
      )),
    ),
    Ok((_, keys)) => (keys, None),
    Err(e) => (
      HashMap::new(),
      Some(format!(
        "Failed to read the server keys of database '{}' | {e:#}",
        database.db_name
      )),
    ),
  }
}

/// What Core knows of a server's key, in `info`. Keys rotate daily,
/// so the ones in a backup are no longer the agents'.
const KEY_FIELDS: [&str; 4] = [
  "public_key",
  "public_key_post_quantum",
  "pending_public_key",
  "pending_public_key_post_quantum",
];

/// The number of servers, and the key fields of each one which has a
/// key, as a `$set`, by the server's id.
async fn server_keys(
  database: &DatabaseConfig,
) -> anyhow::Result<(usize, HashMap<String, Document>)> {
  let db = database::init(database).await?;
  let mut servers = db
    .collection::<Document>("Server")
    .find(Document::new())
    .await
    .context("Failed to query servers")?;
  let mut keys = HashMap::new();
  let mut count = 0;
  while let Some(server) =
    servers.try_next().await.context("Failed to read servers")?
  {
    count += 1;
    let (Some(id), Ok(info)) =
      (server.get("_id"), server.get_document("info"))
    else {
      continue;
    };
    // Without a current key, the backup's is the better one to keep.
    if info.get_str("public_key").unwrap_or_default().is_empty() {
      continue;
    }
    let set = KEY_FIELDS
      .iter()
      .map(|field| {
        let key = info.get_str(field).unwrap_or_default();
        (format!("info.{field}"), Bson::from(key))
      })
      .collect::<Document>();
    keys.insert(id.to_string(), set);
  }
  Ok((count, keys))
}

async fn set_server_keys(
  db: &Database,
  keys: &HashMap<String, Document>,
) -> anyhow::Result<Vec<String>> {
  let collection = db.collection::<Document>("Server");
  let servers: Vec<Document> = collection
    .find(Document::new())
    .await
    .context("Failed to query the restored servers")?
    .try_collect()
    .await
    .context("Failed to read the restored servers")?;
  let mut by_hand = Vec::new();
  for server in servers {
    let id = server.get("_id").context("Server without an _id")?;
    let name = server.get_str("name").unwrap_or_default();
    let set = match keys.get(&id.to_string()) {
      Some(set) => collection
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
        .map_err(|e| warn!("Failed to set the key of {name} | {e:#}"))
        .is_ok(),
      None => false,
    };
    // Core doesn't show the templates of 2.4.
    let template = server.get_bool("template").unwrap_or_default();
    if !set && !template {
      by_hand.push(name.to_string());
    }
  }
  by_hand.sort();
  Ok(by_hand)
}

/// Sets the password, ending the account's login sessions.
async fn set_password(
  database: &DatabaseConfig,
  username: &str,
  password: &str,
) -> anyhow::Result<()> {
  database::Client::new(database)
    .await?
    .set_user_password_by_username(username, password)
    .await
}

async fn clear_2fa(
  database: &DatabaseConfig,
  username: &str,
) -> anyhow::Result<()> {
  database::Client::new(database)
    .await?
    .clear_user_2fa_methods(username)
    .await
}

/// Stops the account from logging in. Refused when nobody could log
/// in without it ([who_can_log_in]): no command enables one again.
async fn disable_user(
  database: &DatabaseConfig,
  username: &str,
) -> anyhow::Result<()> {
  // Untyped, so it works on databases Core hasn't migrated yet.
  let users = database::Client::new(database)
    .await?
    .users
    .clone_with_type::<Document>();
  let all: Vec<Document> = users
    .find(Document::new())
    .await
    .context("Failed to query database for users")?
    .try_collect()
    .await
    .context("Failed to query database for users")?;
  let index = all
    .iter()
    .position(|user| user.get_str("username") == Ok(username))
    .context("No user found with given username")?;
  let id = all[index].get("_id").context("User without an _id")?;

  let mut accounts =
    all.iter().map(Account::from_document).collect::<Vec<_>>();
  let before = who_can_log_in(&accounts)[index];
  accounts[index].enabled = false;
  let others = who_can_log_in(&accounts).into_iter().max();
  if others < Some(before) {
    return Err(anyhow!(
      "'{username}' is the last account that can log in as admin: \
      disabling it would lock everybody out{}",
      if others == Some(LogIn::NeedsPassword) {
        ". Set a password for another admin first, with 'core set-password'"
      } else {
        ""
      }
    ));
  }
  users
    .update_one(
      doc! { "_id": id },
      doc! { "$set": { "enabled": false } },
    )
    .await
    .context("Failed to disable the user on database")?;
  Ok(())
}

/// The new password, never taken from the command line, where the
/// process list and the shell history would show it.
fn read_password(from_pipe: bool) -> anyhow::Result<String> {
  let stdin = std::io::stdin();
  let password = match (from_pipe, stdin.is_terminal()) {
    (true, false) => {
      let mut input = String::new();
      stdin
        .lock()
        .read_to_string(&mut input)
        .context("Failed to read the password from stdin")?;
      strip_line_ending(input)
    }
    (false, true) => {
      let password = prompt_hidden("New password: ")?;
      if password != prompt_hidden("New password (again): ")? {
        return Err(anyhow!("The two passwords differ"));
      }
      password
    }
    (true, true) => {
      return Err(anyhow!(
        "'--stdin' reads from a pipe: leave it out to type the password"
      ));
    }
    (false, false) => {
      return Err(anyhow!(
        "There is no terminal to ask on: pipe the password in with '--stdin' ('docker exec' needs '-it' to ask, '-i' to pipe)"
      ));
    }
  };
  if password.is_empty() {
    return Err(anyhow!("The new password is empty"));
  }
  Ok(password)
}

/// Without one trailing line ending, as `echo` adds.
fn strip_line_ending(mut input: String) -> String {
  if input.ends_with('\n') {
    input.pop();
    if input.ends_with('\r') {
      input.pop();
    }
  }
  input
}

/// The terminal settings to restore while the echo is turned off.
static ECHO_OFF: Mutex<Option<rustix::termios::Termios>> =
  Mutex::new(None);

/// Asks for one line on the terminal without echoing it.
fn prompt_hidden(prompt: &str) -> anyhow::Result<String> {
  use rustix::termios::{LocalModes, OptionalActions};
  let mut stderr = std::io::stderr();
  write!(stderr, "{prompt}")
    .and_then(|_| stderr.flush())
    .context("Failed to write the prompt")?;
  let stdin = std::io::stdin();
  let original = rustix::termios::tcgetattr(&stdin)
    .context("Failed to read the terminal settings")?;
  let mut hidden = original.clone();
  hidden.local_modes.remove(LocalModes::ECHO);
  // The typed line ending still shows.
  hidden.local_modes.insert(LocalModes::ECHONL);
  *ECHO_OFF.lock().unwrap_or_else(|e| e.into_inner()) =
    Some(original);
  rustix::termios::tcsetattr(&stdin, OptionalActions::Now, &hidden)
    .context("Failed to turn off the terminal echo")?;
  let mut line = String::new();
  let read = stdin.lock().read_line(&mut line);
  restore_terminal();
  read.context("Failed to read from the terminal")?;
  Ok(strip_line_ending(line))
}

/// Turns the terminal echo back on, if a prompt turned it off.
fn restore_terminal() {
  let original =
    ECHO_OFF.lock().unwrap_or_else(|e| e.into_inner()).take();
  if let Some(original) = original {
    let _ = rustix::termios::tcsetattr(
      std::io::stdin(),
      rustix::termios::OptionalActions::Now,
      &original,
    );
  }
}

#[cfg(test)]
mod tests {
  use database::mungos::mongodb::bson::from_document;
  use tegu_client::entities::{tegu_timestamp, update::Update};

  use super::*;
  use crate::helpers::index_use::live_database;

  /// A temporary directory, removed on drop.
  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "tegu_core_recovery_test_{}_{name}",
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

  /// The config of the database [live_database] gives for `name`.
  fn config(db: &Database) -> DatabaseConfig {
    DatabaseConfig {
      uri: std::env::var("TEGU_TEST_MONGO_URI").unwrap(),
      db_name: db.name().to_string(),
      ..Default::default()
    }
  }

  async fn insert(
    db: &Database,
    collection: &str,
    document: Document,
  ) {
    db.collection(collection)
      .insert_one(document)
      .await
      .unwrap();
  }

  /// Every document of every collection, in order.
  async fn contents(db: &Database) -> Vec<(String, Vec<Document>)> {
    let mut names = db.list_collection_names().await.unwrap();
    names.sort();
    let mut contents = Vec::new();
    for name in names {
      let documents: Vec<Document> = db
        .collection(&name)
        .find(Document::new())
        .sort(doc! { "_id": 1 })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
      contents.push((name, documents));
    }
    contents
  }

  async fn back_up(db: &Database, dir: &Path) {
    let folder = dir.join(utils::backup_folder_name(
      Timestamp::now(),
      &TimeZone::UTC,
    ));
    utils::backup_to(db, &folder, &dir.join("Stats.gz"))
      .await
      .unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn restore_refuses_a_database_with_data() {
    let source = live_database("refuse_source").await;
    let target = live_database("refuse_target").await;
    insert(&source, "Server", doc! { "name": "old" }).await;
    insert(&target, "Tag", doc! { "name": "kept" }).await;
    let dir = TestDir::new("refuse");
    back_up(&source, &dir.0).await;
    let before = contents(&target).await;

    let e = restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
      &TimeZone::UTC,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("is not empty"), "{e:#}");
    assert_eq!(contents(&target).await, before);

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn restore_brings_back_every_document() {
    let source = live_database("every_source").await;
    let target = live_database("every_target").await;
    for n in 0..3i64 {
      insert(&source, "Server", doc! { "name": format!("s{n}") })
        .await;
      insert(&source, "Stats", doc! { "ts": 1_700_000_000_000 + n })
        .await;
      insert(&source, "User", doc! { "username": format!("u{n}") })
        .await;
    }
    let dir = TestDir::new("every");
    back_up(&source, &dir.0).await;

    let Restored {
      by_hand, before_v3, ..
    } = restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
      &TimeZone::UTC,
    )
    .await
    .unwrap();
    // These servers never had a key.
    assert_eq!(by_hand, ["s0", "s1", "s2"]);
    assert!(before_v3);
    let restored = contents(&target).await;
    assert_eq!(restored.len(), 3);
    for ((name, restored), (_, documents)) in
      restored.iter().zip(contents(&source).await)
    {
      assert_eq!(restored, &documents, "{name}");
    }

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  /// The database knows whether 3.0 used it, whatever the backup's
  /// folder is called. The backup before the upgrade has the claim of
  /// the Core which made it, but no step which is done.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn a_restore_knows_a_database_from_before_v3() {
    let source = live_database("version_source").await;
    let target = live_database("version_target").await;
    let dir = TestDir::new("version");
    let before_v3 = async || {
      back_up(&source, &dir.0).await;
      let folder = &utils::backup_folders(&dir.0).await.unwrap()[0];
      let renamed = dir.0.join("before-3.0.0");
      std::fs::rename(&folder.path, &renamed).unwrap();
      target.drop().await.unwrap();
      let restored = restore(
        &config(&source),
        &dir.0,
        target.name(),
        Some(&renamed),
        source.name(),
        &TimeZone::UTC,
      )
      .await
      .unwrap();
      std::fs::remove_dir_all(&renamed).unwrap();
      restored.before_v3
    };
    insert(&source, "Server", doc! { "name": "s" }).await;
    insert(&source, "Upgrade", doc! { "_id": "claim" }).await;
    assert!(before_v3().await);
    insert(
      &source,
      "Upgrade",
      doc! { "_id": "3.0.0/backup", "ts": 1_700_000_000_000i64 },
    )
    .await;
    assert!(!before_v3().await);

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  /// Komodo 2.4 reads the database's name from its own variable only,
  /// and nothing has to be set for the name Core uses already.
  #[test]
  fn a_restore_says_how_to_use_the_database() {
    let other = how_to_use("restored", "komodo", false);
    assert!(other.contains("TEGU_DATABASE_DB_NAME"), "{other}");
    assert!(other.contains("'restored'"), "{other}");
    // Core refuses two different names.
    assert!(
      other.contains("delete a line KOMODO_DATABASE_DB_NAME"),
      "{other}"
    );
    assert!(!other.contains("2.4"), "{other}");

    let same = how_to_use("komodo", "komodo", false);
    assert!(same.contains("only restart Core"), "{same}");
    assert!(!same.contains("DB_NAME"), "{same}");

    let old = "KOMODO_DATABASE_DB_NAME";
    for (into, tegu) in [("restored", other), ("komodo", same)] {
      let text = how_to_use(into, "komodo", true);
      let added = text.strip_prefix(&tegu).unwrap();
      assert!(added.contains(old), "{text}");
      assert!(added.contains(&format!("'{into}'")), "{text}");
    }
  }

  /// The backup was running when it read its own Update. The next
  /// start of Core would call it failed. That is right for any other
  /// which was interrupted, also for an earlier backup.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn only_the_restored_backup_itself_was_successful() {
    let source = live_database("backup_source").await;
    let target = live_database("backup_target").await;
    let running = |operation: Operation, seconds_ago: i64| Update {
      operation,
      start_ts: tegu_timestamp() - seconds_ago * 1000,
      logs: vec![Log::simple("Started", String::new())],
      status: UpdateStatus::InProgress,
      ..Default::default()
    };
    let backup = Operation::BackupCoreDatabase;
    let own = running(backup.clone(), 1);
    for update in [
      &running(backup.clone(), 24 * 60 * 60),
      &running(backup.clone(), 10),
      &running(backup.clone(), -60 * 60),
      &running(Operation::CleanDisk, 1),
      &own,
    ] {
      insert(&source, "Update", to_document(update).unwrap()).await;
    }
    let dir = TestDir::new("backup");
    back_up(&source, &dir.0).await;
    let updates = async |db: &Database| {
      contents(db)
        .await
        .into_iter()
        .find(|(name, _)| name == "Update")
        .unwrap()
        .1
    };
    let mut before = updates(&source).await;
    let restored = async |folder: &Path| {
      target.drop().await.unwrap();
      restore(
        &config(&source),
        &dir.0,
        target.name(),
        Some(folder),
        source.name(),
        &TimeZone::UTC,
      )
      .await
      .unwrap();
      updates(&target).await
    };
    let folder =
      utils::backup_folders(&dir.0).await.unwrap()[0].path.clone();

    let mut after = restored(&folder).await;
    let closed = after.pop().unwrap();
    let still_running = before.pop().unwrap();
    assert_eq!(after, before);
    let closed: Update = from_document(closed).unwrap();
    assert!(closed.success);
    assert_eq!(closed.status, UpdateStatus::Complete);
    // Without one, the UI says "ongoing".
    assert_eq!(closed.end_ts, Some(own.start_ts));
    let [first, note] = closed.logs.try_into().unwrap();
    assert_eq!(first.stage, "Started");
    assert!(note.success);
    assert_eq!(
      note.stdout,
      "This database was restored from this backup."
    );
    before.push(still_running);

    // The backup before an upgrade has no Update of its own.
    let upgrade = dir.0.join("before-3.0.0");
    std::fs::rename(&folder, &upgrade).unwrap();
    assert_eq!(restored(&upgrade).await, before);
    // Nor has one made at another time.
    let another = dir.0.join("2026-01-01_01-00-00");
    std::fs::rename(&upgrade, &another).unwrap();
    assert_eq!(restored(&another).await, before);
    std::fs::rename(&another, &folder).unwrap();

    // It failed: documents are missing, or it never finished.
    let skipped = folder.join(utils::SKIPPED_MARKER);
    std::fs::write(&skipped, "[Tag]: 1 document").unwrap();
    assert_eq!(restored(&folder).await, before);
    std::fs::remove_file(&skipped).unwrap();
    // It finished, but a part of it is damaged now.
    let damaged = folder.join("Tag.gz");
    std::fs::write(&damaged, "damaged").unwrap();
    assert_eq!(restored(&folder).await, before);
    std::fs::remove_file(&damaged).unwrap();
    std::fs::remove_file(folder.join(utils::COMPLETE_MARKER))
      .unwrap();
    assert_eq!(restored(&folder).await, before);

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn restore_takes_the_current_server_keys() {
    let source = live_database("keys_source").await;
    let target = live_database("keys_target").await;
    let lost = live_database("keys_lost").await;
    let missing = live_database("keys_missing").await;
    let info = |key: &str| {
      doc! {
        "public_key": format!("{key}-public"),
        "public_key_post_quantum": format!("{key}-pq"),
        "pending_public_key": format!("{key}-pending"),
        "pending_public_key_post_quantum": format!("{key}-pending-pq"),
      }
    };
    for name in ["emptied", "kept", "removed", "unset"] {
      insert(
        &source,
        "Server",
        doc! { "name": name, "info": info("old") },
      )
      .await;
    }
    // Core shows no templates of 2.4, so nobody can accept their key.
    insert(
      &source,
      "Server",
      doc! { "name": "blueprint", "template": true, "info": {} },
    )
    .await;
    let dir = TestDir::new("keys");
    back_up(&source, &dir.0).await;
    let servers = source.collection::<Document>("Server");
    servers
      .update_one(
        doc! { "name": "kept" },
        doc! { "$set": { "info": info("new") } },
      )
      .await
      .unwrap();
    // No current key to take: the backup's stays.
    servers
      .update_one(
        doc! { "name": "emptied" },
        doc! { "$set": { "info.public_key": "" } },
      )
      .await
      .unwrap();
    servers
      .update_one(
        doc! { "name": "unset" },
        doc! { "$unset": { "info": "" } },
      )
      .await
      .unwrap();
    servers
      .delete_one(doc! { "name": "removed" })
      .await
      .unwrap();
    let before = contents(&source).await;

    let Restored { by_hand, .. } = restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
      &TimeZone::UTC,
    )
    .await
    .unwrap();
    assert_eq!(by_hand, ["emptied", "removed", "unset"]);
    for (name, key) in [
      ("kept", "new"),
      ("emptied", "old"),
      ("unset", "old"),
      ("removed", "old"),
    ] {
      let restored = target
        .collection::<Document>("Server")
        .find_one(doc! { "name": name })
        .await
        .unwrap()
        .unwrap();
      assert_eq!(
        restored.get_document("info").unwrap(),
        &info(key),
        "{name}"
      );
    }
    assert_eq!(contents(&source).await, before);

    // Without a database to take them from, every server.
    let Restored { by_hand, .. } = restore(
      &config(&source),
      &dir.0,
      lost.name(),
      None,
      missing.name(),
      &TimeZone::UTC,
    )
    .await
    .unwrap();
    assert_eq!(by_hand, ["emptied", "kept", "removed", "unset"]);

    for db in [source, target, lost] {
      db.drop().await.unwrap();
    }
  }

  /// Whoever uses such a database all the same has its servers
  /// connected.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn a_damaged_backup_gets_the_current_server_keys() {
    let source = live_database("damaged_source").await;
    let target = live_database("damaged_target").await;
    insert(&source, "Tag", doc! { "name": "lost" }).await;
    insert(
      &source,
      "Server",
      doc! { "name": "web-1", "info": { "public_key": "old" } },
    )
    .await;
    let dir = TestDir::new("damaged");
    back_up(&source, &dir.0).await;
    source
      .collection::<Document>("Server")
      .update_one(
        doc! {},
        doc! { "$set": { "info.public_key": "new" } },
      )
      .await
      .unwrap();
    let folder = &utils::backup_folders(&dir.0).await.unwrap()[0];
    std::fs::write(folder.path.join("Tag.gz"), "damaged").unwrap();

    let restored = restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
      &TimeZone::UTC,
    )
    .await
    .unwrap();
    let server = target
      .collection::<Document>("Server")
      .find_one(doc! {})
      .await
      .unwrap()
      .unwrap();
    let info = server.get_document("info").unwrap();
    assert_eq!(info.get_str("public_key"), Ok("new"));
    assert!(restored.by_hand.is_empty());
    let e = restored.check().unwrap_err().to_string();
    let (says, missing) = e.split_once('\n').unwrap();
    assert!(says.contains("server keys were taken over."), "{e}");
    assert!(
      missing.starts_with("[Tag]: Everything after line 0"),
      "{e}"
    );
    assert_eq!(missing.lines().count(), 1, "{e}");

    // Without the servers, no key was taken over.
    std::fs::write(folder.path.join("Server.gz"), "damaged").unwrap();
    target.drop().await.unwrap();
    let e = restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
      &TimeZone::UTC,
    )
    .await
    .unwrap()
    .check()
    .unwrap_err()
    .to_string();
    assert!(!e.contains("taken over"), "{e}");
    assert!(e.contains("\n[Server]: "), "{e}");

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  /// A mistyped `--keys-from` is an empty database, not an error:
  /// it has to be said, as does a database which can't be read.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn a_keys_database_without_servers_is_warned_about() {
    let db = live_database("keys_typo").await;
    let (keys, warning) = current_keys(&config(&db)).await;
    assert!(keys.is_empty());
    let warning = warning.unwrap();
    assert!(warning.contains("holds no servers"), "{warning}");
    assert!(warning.contains(db.name()), "{warning}");

    let unreadable = DatabaseConfig {
      uri: String::from("not a uri"),
      ..config(&db)
    };
    let (keys, warning) = current_keys(&unreadable).await;
    assert!(keys.is_empty());
    let warning = warning.unwrap();
    assert!(warning.contains("Failed to read"), "{warning}");

    insert(&db, "Server", doc! { "name": "s" }).await;
    assert_eq!(current_keys(&config(&db)).await.1, None);
    db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn the_last_admin_is_not_disabled() {
    let db = live_database("last_admin").await;
    let local =
      doc! { "type": "Local", "data": { "password": "hash" } };
    let service =
      doc! { "type": "Service", "data": { "description": "" } };
    let external = doc! { "type": "External", "data": { "provider_id": "github" } };
    for (username, enabled, admin, super_admin, config) in [
      ("boss", true, false, true, &local),
      ("admin", true, true, false, &local),
      ("off", false, true, true, &local),
      ("user", true, false, false, &local),
      // Neither can log in once "admin" is disabled.
      ("bot", true, true, true, &service),
      ("github", true, true, false, &external),
    ] {
      insert(
        &db,
        "User",
        doc! {
          "username": username,
          "enabled": enabled,
          "admin": admin,
          "super_admin": super_admin,
          "config": config,
        },
      )
      .await;
    }
    let config = config(&db);
    // Neither needs another admin: no admin, and disabled already.
    disable_user(&config, "user").await.unwrap();
    disable_user(&config, "off").await.unwrap();
    disable_user(&config, "boss").await.unwrap();
    let e = disable_user(&config, "admin").await.unwrap_err();
    assert!(e.to_string().contains("the last account"), "{e}");
    assert!(e.to_string().contains("set-password"), "{e}");
    let admin = db
      .collection::<Document>("User")
      .find_one(doc! { "username": "admin" })
      .await
      .unwrap()
      .unwrap();
    assert!(admin.get_bool("enabled").unwrap());
    db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
  async fn set_password_ends_sessions() {
    let db = live_database("set_password").await;
    insert(
      &db,
      "User",
      doc! {
        "username": "admin",
        "enabled": true,
        "config": { "type": "Local", "data": { "password": "old" } },
        "totp": { "secret": "s" },
      },
    )
    .await;
    let user = async || {
      db.collection::<Document>("User")
        .find_one(doc! { "username": "admin" })
        .await
        .unwrap()
        .unwrap()
    };

    set_password(&config(&db), "admin", "a new password")
      .await
      .unwrap();
    let after = user().await;
    let password = after
      .get_document("config")
      .and_then(|c| c.get_document("data"))
      .and_then(|d| d.get_str("password"))
      .unwrap();
    assert!(password.starts_with("$2"), "{password}");
    let sessions = after.get_document("sessions").unwrap();
    assert!(sessions.get_i64("valid_after").unwrap() > 0);
    assert_eq!(sessions.get_str("kept").unwrap(), "");

    clear_2fa(&config(&db), "admin").await.unwrap();
    assert!(!user().await.contains_key("totp"));
    disable_user(&config(&db), "admin").await.unwrap();
    assert!(!user().await.get_bool("enabled").unwrap());

    // A mistyped name is no success.
    for e in [
      set_password(&config(&db), "nobody", "a new password").await,
      clear_2fa(&config(&db), "nobody").await,
      disable_user(&config(&db), "nobody").await,
    ] {
      let e = e.unwrap_err().to_string();
      assert!(e.contains("No user found"), "{e}");
    }

    db.drop().await.unwrap();
  }

  #[test]
  fn one_trailing_line_ending_is_dropped() {
    let strip = |input: &str| strip_line_ending(input.to_string());
    assert_eq!(strip("hunter2\n"), "hunter2");
    assert_eq!(strip("hunter2\r\n"), "hunter2");
    assert_eq!(strip(" spaced \n\n"), " spaced \n");
  }
}
