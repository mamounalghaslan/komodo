//! The backup of Core's database, which the BackupCoreDatabase
//! execution takes (nightly, as a fixed job: [crate::jobs]). `core
//! restore` reads it back.

use std::{fmt::Write as _, path::Path};

use anyhow::Context as _;
use database::{mungos::mongodb::Database, utils};
use formatting::format_serror;
use jiff::{Timestamp, tz::TimeZone};
use komodo_client::entities::{komodo_timestamp, update::Log};

use crate::{
  config::{backup_settings_note, core_config},
  helpers::timezone::named_timezone,
  state::db_client,
};

const STAGE: &str = "Backup Core Database";

/// Backs up Core's database into a new dated folder of
/// `backups_folder`, then prunes by `max_backups`. What happened is
/// the Log of the backup's Update.
pub async fn run_nightly() -> Log {
  let config = core_config();
  let mut log = backup_and_prune(
    &db_client().db,
    &config.backups_folder,
    config.max_backups,
    &timezone(),
    Timestamp::now(),
  )
  .await;
  // Shown with the backup too, where an admin looks more than in
  // Core's log.
  if let Some(note) = backup_settings_note() {
    log.stdout.push_str(note);
    log.stdout.push('\n');
  }
  log
}

/// The zone the backup folders are named in, the one the schedules
/// run in.
pub fn timezone() -> TimeZone {
  match core_config().timezone.as_str() {
    "" => TimeZone::system(),
    name => named_timezone(name).unwrap_or_else(|e| {
      warn!("Naming the backups in the system time zone | {e:#}");
      TimeZone::system()
    }),
  }
}

/// [run_nightly] with everything it takes from Core given, the time
/// too: it names the folder, to the second.
async fn backup_and_prune(
  db: &Database,
  backups_folder: &Path,
  max_backups: u16,
  timezone: &TimeZone,
  at: Timestamp,
) -> Log {
  let start_ts = komodo_timestamp();
  let folder =
    backups_folder.join(utils::backup_folder_name(at, timezone));
  let backup =
    utils::backup_to(db, &folder, &backups_folder.join("Stats.gz"))
      .await;

  let mut stdout = String::new();
  let stderr;
  let mut success = false;
  match backup {
    Ok(backup) => {
      // The rest is in the folder, and can be restored.
      success = backup.skipped.is_empty();
      stderr = backup.skipped.join("\n");
      let _ = writeln!(stdout, "Backed up to {folder:?}");
      for (collection, count) in backup.counts {
        if count > 0 {
          let items = if count == 1 { "item" } else { "items" };
          let _ = writeln!(
            stdout,
            "[{collection}]: Backed up {count} {items}"
          );
        }
      }
    }
    Err(e) => {
      error!("The database backup failed | {e:#}");
      stderr = format_serror(&e.into());
    }
  }

  // A failed backup is pruned after too: one failing every night
  // leaves a failed folder each time, which only a prune caps. It
  // never takes a complete backup the failed one would have replaced,
  // see [utils::prune_plan].
  if max_backups > 0
    && let Err(e) =
      prune(backups_folder, max_backups, &mut stdout).await
  {
    // The backup stands either way, the next one prunes again.
    warn!("{e:#}");
    let _ = writeln!(stdout, "{e:#}");
  }

  Log {
    stage: STAGE.to_string(),
    stdout,
    stderr,
    success,
    start_ts,
    end_ts: komodo_timestamp(),
    ..Default::default()
  }
}

/// Removes the backup folders [utils::prune_plan] names, noting each
/// in `stdout`.
async fn prune(
  backups_folder: &Path,
  max_backups: u16,
  stdout: &mut String,
) -> anyhow::Result<()> {
  let folders = utils::backup_folders(backups_folder)
    .await
    .context("Failed to read backups folder for prune")?;
  for path in utils::prune_plan(&folders, max_backups as usize) {
    match tokio::fs::remove_dir_all(&path).await.with_context(|| {
      format!("Failed to delete backup folder at {path:?}")
    }) {
      Ok(()) => {
        info!("Pruned old backup {path:?}");
        let _ = writeln!(stdout, "Pruned old backup {path:?}");
      }
      Err(e) => {
        warn!("{e:#}");
        let _ = writeln!(stdout, "{e:#}");
      }
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use std::path::PathBuf;

  use database::{
    bson::doc,
    utils::{BackupFolder, SKIPPED_MARKER, backup_folders},
  };
  use jiff::{SignedDuration, Timestamp, tz::TimeZone};

  use super::*;
  use crate::helpers::index_use::{insert_unwritable, live_database};

  /// A temporary directory, removed on drop.
  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "komodo_core_backup_test_{}_{name}",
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

  /// The time of the `night`th run: a day apart, so every run has a
  /// folder of its own without waiting.
  fn night(night: i64) -> Timestamp {
    "2026-12-01T01:00:00Z".parse::<Timestamp>().unwrap()
      + SignedDuration::from_hours(24 * night)
  }

  fn names(folders: &[BackupFolder]) -> Vec<String> {
    folders
      .iter()
      .map(|folder| {
        folder.path.file_name().unwrap().to_str().unwrap().into()
      })
      .collect()
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn the_nightly_backup_is_complete_and_pruned() {
    let db = live_database("nightly_backup").await;
    for collection in ["Server", "Stats"] {
      db.collection(collection)
        .insert_one(doc! { "name": "one" })
        .await
        .unwrap();
    }
    let dir = TestDir::new("nightly");
    let run = async |at: i64, max_backups: u16| {
      backup_and_prune(
        &db,
        &dir.0,
        max_backups,
        &TimeZone::UTC,
        night(at),
      )
      .await
    };

    for at in 0..15 {
      let log = run(at, 14).await;
      assert!(log.success, "{}", log.stderr);
      assert_eq!(log.stage, "Backup Core Database");
      assert!(
        log.stdout.contains("[Server]: Backed up 1 item"),
        "{}",
        log.stdout
      );
    }
    let folders = backup_folders(&dir.0).await.unwrap();
    assert_eq!(folders.len(), 14);
    assert!(folders.iter().all(|folder| folder.complete));
    assert_eq!(names(&folders)[0], "2026-12-02_01-00-00");
    // The fourteen folders, and the one Stats file they share.
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 15);
    assert!(dir.0.join("Stats.gz").is_file());

    // A failed backup (a directory where the Stats file goes) is
    // reported naming the collection, and pruned after too: the
    // count lowered to 13 takes the oldest, and the failed folder
    // doesn't count towards the complete ones.
    std::fs::remove_file(dir.0.join("Stats.gz")).unwrap();
    std::fs::create_dir(dir.0.join("Stats.gz")).unwrap();
    let log = run(15, 13).await;
    assert!(!log.success);
    assert!(log.stderr.contains("[Stats]"), "{}", log.stderr);
    assert!(log.stderr.contains("incomplete"), "{}", log.stderr);
    assert!(
      log.stdout.contains("2026-12-02_01-00-00"),
      "{}",
      log.stdout
    );
    let folders = backup_folders(&dir.0).await.unwrap();
    assert_eq!(folders.len(), 14);
    assert_eq!(folders.iter().filter(|f| f.complete).count(), 13);
    assert!(folders.last().unwrap().failed());

    // A document which can't be written: the backup has the rest,
    // and the run counts as failed, naming it.
    std::fs::remove_dir(dir.0.join("Stats.gz")).unwrap();
    insert_unwritable(&db, "Tag").await;
    let log = run(16, 14).await;
    assert!(!log.success);
    assert!(
      log.stderr.contains("[Tag]: 1 document can't"),
      "{}",
      log.stderr
    );
    assert!(
      log.stdout.contains("[Server]: Backed up 1 item"),
      "{}",
      log.stdout
    );
    let folders = backup_folders(&dir.0).await.unwrap();
    // The one a restore picks. It says what is missing, the others
    // miss nothing.
    let (last, others) = folders.split_last().unwrap();
    assert!(last.complete);
    let marker =
      std::fs::read_to_string(last.path.join(SKIPPED_MARKER));
    assert_eq!(marker.unwrap().trim_end(), log.stderr);
    for other in others {
      assert!(!other.path.join(SKIPPED_MARKER).exists());
    }
    db.collection::<database::bson::Document>("Tag")
      .drop()
      .await
      .unwrap();

    // 0 prunes nothing.
    let before = backup_folders(&dir.0).await.unwrap().len();
    assert!(run(17, 0).await.success);
    assert_eq!(
      backup_folders(&dir.0).await.unwrap().len(),
      before + 1
    );

    db.drop().await.unwrap();
  }
}
