//! The two fixed daily jobs: the rotation of the server keys and the
//! backup of the database. When they run is in the MonitorSettings;
//! how a run went is in the Updates of the execution each one runs,
//! the same one "Run now" runs.

use anyhow::{Context, anyhow};
use database::mungos::mongodb::bson::{Document, doc};
use formatting::format_serror;
use jiff::{Timestamp, tz::TimeZone};
use komodo_client::{
  api::execute::{BackupCoreDatabase, RotateAllServerKeys},
  entities::{
    Operation,
    monitor_settings::{
      JobKind, JobListItem, JobRun, JobSettings, MonitorSettings,
    },
    update::{Update, UpdateStatus},
    user::system_user,
  },
};
use tokio::sync::{Mutex, MutexGuard};

use crate::{
  api::execute::{ExecuteRequest, run_inline},
  config::core_config,
  helpers::{query::get_monitor_settings, timezone::named_timezone},
  monitor::job_finished,
  state::db_client,
};

const JOBS: [JobKind; 2] =
  [JobKind::RotateServerKeys, JobKind::BackupDatabase];

/// The job which the execution is a run of, if any.
pub fn job_of(request: &ExecuteRequest) -> Option<JobKind> {
  match request {
    ExecuteRequest::RotateAllServerKeys(_) => {
      Some(JobKind::RotateServerKeys)
    }
    ExecuteRequest::BackupCoreDatabase(_) => {
      Some(JobKind::BackupDatabase)
    }
    _ => None,
  }
}

/// The operation of the Updates of a job's runs.
fn operation(job: JobKind) -> Operation {
  match job {
    JobKind::RotateServerKeys => Operation::RotateAllServerKeys,
    JobKind::BackupDatabase => Operation::BackupCoreDatabase,
  }
}

/// Why a run was refused: the same job is running. That is not a
/// failed run of the job, so it opens no alert.
#[derive(Debug)]
pub struct AlreadyRunning(JobKind);

impl std::fmt::Display for AlreadyRunning {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let job = match self.0 {
      JobKind::RotateServerKeys => "Key rotation",
      JobKind::BackupDatabase => "Backup",
    };
    write!(f, "{job} already in progress, try again once it finishes")
  }
}

impl std::error::Error for AlreadyRunning {}

/// Held by a run of the job until it is done. Another run meanwhile is
/// refused with [AlreadyRunning].
pub fn lock_run(
  job: JobKind,
) -> anyhow::Result<MutexGuard<'static, ()>> {
  static ROTATION: Mutex<()> = Mutex::const_new(());
  static BACKUP: Mutex<()> = Mutex::const_new(());
  let lock = match job {
    JobKind::RotateServerKeys => &ROTATION,
    JobKind::BackupDatabase => &BACKUP,
  };
  lock.try_lock().map_err(|_| AlreadyRunning(job).into())
}

fn job_settings(
  settings: &MonitorSettings,
  job: JobKind,
) -> &JobSettings {
  match job {
    JobKind::RotateServerKeys => &settings.rotate_server_keys,
    JobKind::BackupDatabase => &settings.backup_database,
  }
}

/// The hour and minute of a job's time, which is `HH:MM` (24 h).
pub fn parse_time(time: &str) -> anyhow::Result<(i8, i8)> {
  let parse = || {
    let (hour, minute) = time.split_once(':')?;
    let two_digits = |part: &str, below: i8| {
      (part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()))
        .then(|| part.parse::<i8>().ok())?
        .filter(|value| *value < below)
    };
    Some((two_digits(hour, 24)?, two_digits(minute, 60)?))
  };
  parse().with_context(|| {
    format!("The time of a job must be HH:MM (24 h), got '{time}'")
  })
}

/// The first time after `after` that the clock in `tz` shows `time`,
/// once per day. A time the clock skips (spring) is that much later,
/// and one it shows twice (autumn) counts the first time only.
pub fn next_run(
  time: &str,
  tz: &TimeZone,
  after: Timestamp,
) -> anyhow::Result<Timestamp> {
  let (hour, minute) = parse_time(time)?;
  let mut date = tz.to_datetime(after).date();
  loop {
    // The earlier of two, and the later one of a gap.
    let at = tz
      .to_timestamp(date.at(hour, minute, 0, 0))
      .context("Failed to find the next run of the job")?;
    if at > after {
      return Ok(at);
    }
    date = date.tomorrow().context("No day after this one")?;
  }
}

/// The zone the job times are in: the one of Core's config, else the
/// system's.
pub fn job_timezone() -> TimeZone {
  match core_config().timezone.as_str() {
    "" => TimeZone::system(),
    name => named_timezone(name).unwrap_or_else(|e| {
      warn!("Running the jobs in the system time zone | {e:#}");
      TimeZone::system()
    }),
  }
}

/// The next run of one job, kept between the checks of the clock.
#[derive(Default)]
struct Schedule {
  /// The time `next` was found for.
  time: Option<String>,
  next: Option<Timestamp>,
}

impl Schedule {
  /// Whether the job is due at `now`. A new time counts from `now`,
  /// so a time which has passed (also while Core was stopped) is not
  /// made up for.
  fn tick(
    &mut self,
    job: &JobSettings,
    tz: &TimeZone,
    now: Timestamp,
  ) -> bool {
    if !job.enabled {
      *self = Default::default();
      return false;
    }
    let find_next = || {
      next_run(&job.time, tz, now)
        .inspect_err(|e| error!("A job can't be scheduled | {e:#}"))
        .ok()
    };
    if self.time.as_ref() != Some(&job.time) {
      self.time = Some(job.time.clone());
      self.next = find_next();
      return false;
    }
    let due = self.next.is_some_and(|next| now >= next);
    if due {
      self.next = find_next();
    }
    due
  }
}

/// Runs the jobs at their times. The settings are read every second,
/// so a change needs no restart.
pub fn spawn_jobs() {
  tokio::spawn(async move {
    let tz = job_timezone();
    let mut schedules = JOBS.map(|job| (job, Schedule::default()));
    let mut readable = true;
    loop {
      tokio::time::sleep(std::time::Duration::from_secs(1)).await;
      let settings = match get_monitor_settings().await {
        Ok(settings) => settings,
        Err(e) => {
          if std::mem::take(&mut readable) {
            warn!("The jobs wait for their settings | {e:#}");
          }
          continue;
        }
      };
      readable = true;
      let now = Timestamp::now();
      for (job, schedule) in &mut schedules {
        if schedule.tick(job_settings(&settings, *job), &tz, now) {
          // On its own task: a run which takes long, or hangs, holds
          // up neither job.
          tokio::spawn(run(*job));
        }
      }
    }
  });
}

/// One scheduled run. A run which fails is recorded in its Update, and
/// has an alert.
async fn run(job: JobKind) {
  let user = system_user();
  // On its own task, so that a panic counts as a failed run.
  let run = tokio::spawn(async move {
    match job {
      JobKind::RotateServerKeys => {
        run_inline(
          RotateAllServerKeys {},
          ExecuteRequest::RotateAllServerKeys,
          user,
        )
        .await
      }
      JobKind::BackupDatabase => {
        run_inline(
          BackupCoreDatabase {},
          ExecuteRequest::BackupCoreDatabase,
          user,
        )
        .await
      }
    }
  });
  let res = run.await.unwrap_or_else(|e| {
    Err(
      anyhow::Error::from(e).context("The run stopped unexpectedly"),
    )
  });
  // Refused: the run in progress tells how the job went.
  let Some(res) = res.transpose() else {
    return;
  };
  if let Err(e) = &res {
    error!("The scheduled run of {job:?} failed | {e:#}");
  }
  job_finished(job, res).await;
}

/// The runs which were in progress as Core stopped, by their Updates.
/// To be read at startup, before those are finalized.
pub async fn interrupted_runs()
-> anyhow::Result<Vec<(JobKind, Update)>> {
  let mut runs = Vec::new();
  for job in JOBS {
    let update = db_client()
      .updates
      .clone_with_type::<Document>()
      .find_one(doc! {
        "operation": operation(job).as_ref(),
        "status": UpdateStatus::InProgress.as_ref(),
      })
      .sort(doc! { "start_ts": -1 })
      .projection(doc! { "_id": 1 })
      .await
      .context("Failed to query db for interrupted runs of a job")?;
    let Some(update) = update else {
      continue;
    };
    let e = anyhow!("Komodo was stopped during the run");
    let mut update = Update {
      id: update.get_object_id("_id")?.to_hex(),
      ..Default::default()
    };
    update
      .push_error_log("Komodo shutdown", format_serror(&e.into()));
    update.finalize();
    runs.push((job, update));
  }
  Ok(runs)
}

/// The latest finished run of the job, however it was started.
async fn last_run(job: JobKind) -> anyhow::Result<Option<JobRun>> {
  let update = db_client()
    .updates
    .find_one(doc! {
      "operation": operation(job).as_ref(),
      "status": UpdateStatus::Complete.as_ref(),
    })
    .sort(doc! { "start_ts": -1 })
    .await
    .context("Failed to query db for the last run of a job")?;
  Ok(update.map(|update| JobRun {
    update_id: update.id,
    ts: update.start_ts,
    success: update.success,
  }))
}

/// Both jobs as they are at `now`.
pub async fn list_jobs(
  now: Timestamp,
) -> anyhow::Result<Vec<JobListItem>> {
  let settings = get_monitor_settings().await?;
  let tz = job_timezone();
  let mut jobs = Vec::new();
  for job in JOBS {
    let JobSettings { enabled, time } =
      job_settings(&settings, job).clone();
    let next_run = enabled
      .then(|| next_run(&time, &tz, now).ok())
      .flatten()
      .map(|at| at.as_millisecond());
    jobs.push(JobListItem {
      job,
      enabled,
      time,
      last_run: last_run(job).await?,
      next_run,
    });
  }
  Ok(jobs)
}

#[cfg(test)]
mod tests {
  use database::mungos::mongodb::bson::oid::ObjectId;
  use komodo_client::{
    api::write::{UpdateDiskLimits, UpdateJob},
    entities::alert::AlertData,
  };
  use mogh_resolver::Resolve;
  use reqwest::StatusCode;

  use crate::api::write::WriteArgs;

  use super::*;

  fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
  }

  fn new_york() -> TimeZone {
    named_timezone("America/New_York").unwrap()
  }

  fn daily(time: &str) -> JobSettings {
    JobSettings {
      enabled: true,
      time: time.to_string(),
    }
  }

  #[test]
  fn next_run_is_today_or_tomorrow() {
    let next = |time, after| {
      next_run(time, &TimeZone::UTC, at(after)).unwrap()
    };
    assert_eq!(
      next("06:00", "2027-01-05T05:59:59Z"),
      at("2027-01-05T06:00:00Z")
    );
    // Not again at the moment it is due.
    assert_eq!(
      next("06:00", "2027-01-05T06:00:00Z"),
      at("2027-01-06T06:00:00Z")
    );
    assert_eq!(
      next("01:00", "2027-12-31T23:00:00Z"),
      at("2028-01-01T01:00:00Z")
    );
    // The time is the one of the zone, not of UTC.
    assert_eq!(
      next_run("06:00", &new_york(), at("2027-01-05T12:00:00Z"))
        .unwrap(),
      at("2027-01-06T11:00:00Z")
    );
  }

  #[test]
  fn next_run_skips_into_daylight_saving() {
    let tz = new_york();
    // 02:30 does not exist on the 14th: 03:30 (EDT) instead.
    let first =
      next_run("02:30", &tz, at("2027-03-14T05:00:00Z")).unwrap();
    assert_eq!(first, at("2027-03-14T07:30:00Z"));
    assert_eq!(
      next_run("02:30", &tz, first).unwrap(),
      at("2027-03-15T06:30:00Z")
    );
  }

  /// 01:30 is shown twice on 2027-11-07 in New York.
  #[test]
  fn an_hour_shown_twice_runs_once() {
    let tz = new_york();
    let job = daily("01:30");
    let mut schedule = Schedule::default();
    let mut due = |now| schedule.tick(&job, &tz, at(now));
    assert!(!due("2027-11-07T04:00:00Z"));
    assert!(due("2027-11-07T05:30:00Z"));
    assert!(!due("2027-11-07T06:30:00Z"));
    assert!(due("2027-11-08T06:30:00Z"));
    // Also for a Core started between the two.
    assert_eq!(
      next_run("01:30", &tz, at("2027-11-07T06:00:00Z")).unwrap(),
      at("2027-11-08T06:30:00Z")
    );
  }

  #[test]
  fn bad_times_are_refused() {
    for time in [
      "25:00", "24:00", "06:60", "6:00", "06:0", "0600", "",
      "06:00 ", "+6:00", "06:00:00",
    ] {
      assert!(parse_time(time).is_err(), "{time:?}");
      assert!(
        next_run(time, &TimeZone::UTC, Timestamp::UNIX_EPOCH)
          .is_err(),
        "{time:?}"
      );
    }
    assert_eq!(parse_time("00:00").unwrap(), (0, 0));
    assert_eq!(parse_time("23:59").unwrap(), (23, 59));
  }

  #[test]
  fn a_changed_time_takes_effect_without_a_restart() {
    let tz = TimeZone::UTC;
    let mut schedule = Schedule::default();
    let mut tick = |job: &JobSettings, now| {
      let due = schedule.tick(job, &tz, at(now));
      (due, schedule.next)
    };
    // A time already past when Core starts is not made up for.
    assert_eq!(
      tick(&daily("06:00"), "2027-01-05T07:00:00Z"),
      (false, Some(at("2027-01-06T06:00:00Z")))
    );
    assert_eq!(
      tick(&daily("08:00"), "2027-01-05T07:00:01Z"),
      (false, Some(at("2027-01-05T08:00:00Z")))
    );
    assert_eq!(
      tick(&daily("08:00"), "2027-01-05T08:00:00Z"),
      (true, Some(at("2027-01-06T08:00:00Z")))
    );
    let off = JobSettings {
      enabled: false,
      ..daily("08:00")
    };
    assert_eq!(tick(&off, "2027-01-06T08:00:00Z"), (false, None));
    // Turned on again after its time: tomorrow.
    assert_eq!(
      tick(&daily("08:00"), "2027-01-06T09:00:00Z"),
      (false, Some(at("2027-01-07T08:00:00Z")))
    );
  }

  /// The run which is in progress tells how the job went.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn a_second_run_is_refused_without_an_alert() {
    crate::encryption::init_test_keys();
    let db = crate::state::init_test_db_client("second_run").await;
    let by_hand = [
      ExecuteRequest::RotateAllServerKeys(RotateAllServerKeys {}),
      ExecuteRequest::BackupCoreDatabase(BackupCoreDatabase {}),
    ];
    let _running = JOBS.map(|job| lock_run(job).unwrap());
    for (job, request) in JOBS.into_iter().zip(by_hand) {
      run(job).await;
      crate::api::execute::inner_handler(
        request,
        system_user().to_owned(),
      )
      .await
      .unwrap();
    }
    // Each has its Update, which says why.
    let mut refused = Vec::new();
    for _ in 0..100 {
      refused = database::mungos::find::find_collect(
        &db.updates,
        doc! { "status": UpdateStatus::Complete.as_ref() },
        None,
      )
      .await
      .unwrap();
      if refused.len() == 4 {
        break;
      }
      tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(refused.len(), 4);
    for update in refused {
      assert!(!update.success);
      let update = crate::helpers::update::find_update(&update.id)
        .await
        .unwrap()
        .unwrap();
      let log = &update.logs.last().unwrap().stderr;
      assert!(log.contains("already in progress"), "{log}");
    }
    // An alert would come right after the Update.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let alerts = db.alerts.count_documents(doc! {}).await.unwrap();
    assert_eq!(alerts, 0);
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn last_run_comes_from_the_updates() {
    crate::encryption::init_test_keys();
    let db = crate::state::init_test_db_client("fixed_jobs").await;
    let now = at("2027-01-05T12:00:00Z");

    let jobs = list_jobs(now).await.unwrap();
    assert_eq!(
      jobs.iter().map(|job| job.job).collect::<Vec<_>>(),
      JOBS
    );
    assert!(
      jobs.iter().all(|job| job.enabled && job.last_run.is_none())
    );
    assert_eq!(jobs[0].time, "06:00");
    assert_eq!(jobs[1].time, "01:00");

    let update = |operation, start_ts, success, status| Update {
      id: ObjectId::new().to_hex(),
      operation,
      start_ts,
      success,
      status,
      ..Default::default()
    };
    let backup = Operation::BackupCoreDatabase;
    let older =
      update(backup.clone(), 1_000, true, UpdateStatus::Complete);
    let latest =
      update(backup.clone(), 2_000, false, UpdateStatus::Complete);
    let running =
      update(backup.clone(), 3_000, false, UpdateStatus::InProgress);
    db.updates
      .insert_many([&latest, &older, &running])
      .await
      .unwrap();
    let jobs = list_jobs(now).await.unwrap();
    assert_eq!(jobs[0].last_run, None);
    assert_eq!(
      jobs[1].last_run,
      Some(JobRun {
        update_id: latest.id,
        ts: 2_000,
        success: false,
      })
    );

    // A scheduled run, and one which fails.
    run(JobKind::RotateServerKeys).await;
    let ran =
      last_run(JobKind::RotateServerKeys).await.unwrap().unwrap();
    assert!(ran.success);
    let lock = crate::resource::lock_key_rotation().unwrap();
    run(JobKind::RotateServerKeys).await;
    drop(lock);
    let failed =
      last_run(JobKind::RotateServerKeys).await.unwrap().unwrap();
    assert!(!failed.success);
    assert_ne!(failed.update_id, ran.update_id);
    let alert = db.alerts.find_one(doc! {}).await.unwrap().unwrap();
    let AlertData::JobFailed { job, update_id, .. } = alert.data
    else {
      panic!("expected JobFailed, got {:?}", alert.data);
    };
    assert_eq!(job, JobKind::RotateServerKeys);
    assert_eq!(update_id, Some(failed.update_id));
    // Started by hand, it closes the alert.
    crate::api::execute::inner_handler(
      ExecuteRequest::RotateAllServerKeys(RotateAllServerKeys {}),
      system_user().to_owned(),
    )
    .await
    .unwrap();
    let mut open = 1;
    for _ in 0..100 {
      let filter = doc! { "resolved": false };
      open = db.alerts.count_documents(filter).await.unwrap();
      if open == 0 {
        break;
      }
      tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(open, 0);

    // The backup which was in progress as Core stopped.
    let [(job, update)] =
      interrupted_runs().await.unwrap().try_into().unwrap();
    assert_eq!(job, JobKind::BackupDatabase);
    assert_eq!(update.id, running.id);
    assert!(!update.success);

    // Changing a job keeps the disk limits and the other job.
    let admin = WriteArgs {
      user: system_user().to_owned(),
    };
    UpdateDiskLimits {
      warning: 60.0,
      critical: 80.0,
    }
    .resolve(&admin)
    .await
    .unwrap();
    let change = |time: &str| UpdateJob {
      job: JobKind::BackupDatabase,
      enabled: false,
      time: time.to_string(),
    };
    let error = change("25:00").resolve(&admin).await.unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
    let settings = change("02:00").resolve(&admin).await.unwrap();
    change("02:00").resolve(&admin).await.unwrap();
    assert_eq!(settings.disk.warning, 60.0);
    assert_eq!(
      settings.rotate_server_keys,
      MonitorSettings::default().rotate_server_keys
    );
    let jobs = list_jobs(now).await.unwrap();
    assert!(!jobs[1].enabled);
    assert_eq!(jobs[1].time, "02:00");
    assert_eq!(jobs[1].next_run, None);
    assert!(jobs[0].next_run.unwrap() > now.as_millisecond());
    // One Update for the limits and one for the job.
    let changes = db
      .updates
      .count_documents(doc! { "operation": "UpdateMonitorSettings" })
      .await
      .unwrap();
    assert_eq!(changes, 2);
  }
}
