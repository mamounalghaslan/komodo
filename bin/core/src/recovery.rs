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
    bson::{Bson, Document, doc},
  },
  utils,
};
use futures_util::TryStreamExt as _;
use komodo_client::entities::{
  config::DatabaseConfig, logger::LOG_APP,
};
use tokio::signal::unix::{SignalKind, signal};

use crate::config::{
  backup_settings_note, core_config, log_unknown_config_keys,
};

/// The `core` command line. Without a command, Core runs.
#[derive(clap::Parser)]
#[command(name = "core", about = "Komodo Core", version)]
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
      let by_hand = restore(
        &config.database,
        &config.backups_folder,
        &into,
        folder.as_deref(),
        keys_from.as_deref().unwrap_or(&config.database.db_name),
      )
      .await?;
      println!("Restored into the database '{into}'.");
      if !by_hand.is_empty() {
        println!(
          "The current keys of these servers weren't found, accept each one's key by hand in its Config tab: {}",
          by_hand.join(", ")
        );
      }
      println!(
        "To use it, set 'database.db_name' (KOMODO_DATABASE_DB_NAME) to '{into}' and restart Core."
      );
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

/// Restores a backup of `backups_folder` into the empty database
/// `into`, with the server keys of the database `keys_from`, which is
/// only read. Gives the names of the restored servers whose key
/// wasn't found there, to be accepted by hand.
async fn restore(
  database: &DatabaseConfig,
  backups_folder: &Path,
  into: &str,
  folder: Option<&Path>,
  keys_from: &str,
) -> anyhow::Result<Vec<String>> {
  let named = |db_name: &str| DatabaseConfig {
    db_name: db_name.to_string(),
    ..database.clone()
  };
  // Read before the restore: should `keys_from` be the database
  // restored into, it is empty now, not after.
  let keys = match server_keys(&named(keys_from)).await {
    Ok(keys) => keys,
    Err(e) => {
      warn!(
        "Failed to read the server keys of database '{keys_from}' | {e:#}"
      );
      HashMap::new()
    }
  };
  let db = database::init(&named(into)).await?;
  utils::restore_into_empty(&db, backups_folder, folder).await?;
  set_server_keys(&db, &keys).await
}

/// What Core knows of a server's key, in `info`. Keys rotate daily,
/// so the ones in a backup are no longer the agents'.
const KEY_FIELDS: [&str; 4] = [
  "public_key",
  "public_key_post_quantum",
  "pending_public_key",
  "pending_public_key_post_quantum",
];

/// The key fields of every server, as a `$set`, by the server's id.
async fn server_keys(
  database: &DatabaseConfig,
) -> anyhow::Result<HashMap<String, Document>> {
  let db = database::init(database).await?;
  let mut servers = db
    .collection::<Document>("Server")
    .find(Document::new())
    .await
    .context("Failed to query servers")?;
  let mut keys = HashMap::new();
  while let Some(server) =
    servers.try_next().await.context("Failed to read servers")?
  {
    let (Some(id), Ok(info)) =
      (server.get("_id"), server.get_document("info"))
    else {
      continue;
    };
    let set = KEY_FIELDS
      .iter()
      .map(|field| {
        let key = info.get_str(field).unwrap_or_default();
        (format!("info.{field}"), Bson::from(key))
      })
      .collect::<Document>();
    keys.insert(id.to_string(), set);
  }
  Ok(keys)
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
    if !set {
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

async fn disable_user(
  database: &DatabaseConfig,
  username: &str,
) -> anyhow::Result<()> {
  let res = database::Client::new(database)
    .await?
    .users
    .update_one(
      doc! { "username": username },
      doc! { "$set": { "enabled": false } },
    )
    .await
    .context("Failed to disable the user on database")?;
  if res.matched_count == 0 {
    return Err(anyhow!("No user found with given username"));
  }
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
  use jiff::{Timestamp, tz::TimeZone};

  use super::*;
  use crate::helpers::index_use::live_database;

  /// A temporary directory, removed on drop.
  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "komodo_core_recovery_test_{}_{name}",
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
      uri: std::env::var("KOMODO_TEST_MONGO_URI").unwrap(),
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
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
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
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("is not empty"), "{e:#}");
    assert_eq!(contents(&target).await, before);

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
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

    restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
    )
    .await
    .unwrap();
    let restored = contents(&target).await;
    assert_eq!(restored.len(), 3);
    // The servers gain the (empty) key fields of the source.
    for ((name, restored), (_, documents)) in
      restored.iter().zip(contents(&source).await)
    {
      assert_eq!(restored, &documents, "{name}");
    }

    source.drop().await.unwrap();
    target.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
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
    for name in ["kept", "removed"] {
      insert(
        &source,
        "Server",
        doc! { "name": name, "info": info("old") },
      )
      .await;
    }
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
    servers
      .delete_one(doc! { "name": "removed" })
      .await
      .unwrap();
    let before = contents(&source).await;

    let by_hand = restore(
      &config(&source),
      &dir.0,
      target.name(),
      None,
      source.name(),
    )
    .await
    .unwrap();
    assert_eq!(by_hand, ["removed"]);
    let restored = target
      .collection::<Document>("Server")
      .find_one(doc! { "name": "kept" })
      .await
      .unwrap()
      .unwrap();
    assert_eq!(restored.get_document("info").unwrap(), &info("new"));
    assert_eq!(contents(&source).await, before);

    // Without a database to take them from, every server.
    let by_hand = restore(
      &config(&source),
      &dir.0,
      lost.name(),
      None,
      missing.name(),
    )
    .await
    .unwrap();
    assert_eq!(by_hand, ["kept", "removed"]);

    for db in [source, target, lost] {
      db.drop().await.unwrap();
    }
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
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
