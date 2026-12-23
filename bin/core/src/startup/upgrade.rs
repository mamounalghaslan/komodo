//! Converts the database of a 2.4 Komodo, once, at the first start of
//! 3.0. It adds and converts, and deletes nothing.
//!
//! Each [Step] is recorded in the `Upgrade` collection when it is
//! done, and is safe to repeat: one which stopped half way runs again
//! at the next start, and leaves alone what it converted before.
//!
//! Works on the raw documents. Most of what it reads belongs to
//! features 3.0 doesn't have, nor types for.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, anyhow};
use database::{
  MONITOR_SETTINGS_ID,
  bson::{Bson, Document, doc, oid::ObjectId, to_bson},
  mungos::mongodb::{Collection, options::ReturnDocument},
  utils::{self, BackupFolder},
};
use futures_util::TryStreamExt as _;
use jiff::{Timestamp, tz::TimeZone};
use komodo_client::entities::{
  Operation, ResourceTarget, komodo_timestamp,
  monitor_settings::{
    DiskAlertRule, DiskLimits, JobSettings, MonitorSettings,
  },
  update::{Log, Update, UpdateStatus},
  user::system_user,
};

use crate::{
  auth::accounts::{Account, LogIn, who_can_log_in},
  config::core_config,
  helpers::{timezone::named_timezone, update::insert_update},
  jobs::{job_timezone, parse_time},
  state::db_client,
};

/// The name of the backup in the backups folder. Not a date, so
/// pruning never takes it for one of the nightly backups.
const BACKUP_NAME: &str = "before-3.0.0";

/// Must run after [crate::encryption::init], which the texts of the
/// summary need, and before anything reads servers, alerters or the
/// jobs.
pub async fn upgrade_to_v3() -> anyhow::Result<()> {
  Upgrade {
    db: db_client(),
    backups_folder: &core_config().backups_folder,
    timezone: job_timezone(),
    now: Timestamp::now(),
  }
  .run(&STEPS)
  .await
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
  Backup,
  ServerRules,
  Jobs,
  Alerters,
  OpenAlerts,
  OnboardingKeys,
  Summary,
}

/// In the order they run.
const STEPS: [Step; 7] = [
  Step::Backup,
  Step::ServerRules,
  Step::Jobs,
  Step::Alerters,
  Step::OpenAlerts,
  Step::OnboardingKeys,
  Step::Summary,
];

impl Step {
  /// The `_id` of its record.
  fn id(self) -> &'static str {
    match self {
      Step::Backup => "3.0.0/backup",
      Step::ServerRules => "3.0.0/server-rules",
      Step::Jobs => "3.0.0/jobs",
      Step::Alerters => "3.0.0/alerters",
      Step::OpenAlerts => "3.0.0/open-alerts",
      Step::OnboardingKeys => "3.0.0/onboarding-keys",
      Step::Summary => "3.0.0/summary",
    }
  }
}

/// Something the summary says: `title: item, item, ...` for the notes
/// with the same title, or only the title without an item.
fn note(title: &str, item: impl Into<String>) -> Document {
  doc! { "title": title, "item": item.into() }
}

struct Upgrade<'a> {
  db: &'a database::Client,
  backups_folder: &'a Path,
  /// The time zone the jobs run in.
  timezone: TimeZone,
  now: Timestamp,
}

impl Upgrade<'_> {
  async fn run(&self, steps: &[Step]) -> anyhow::Result<()> {
    let mut left = Vec::new();
    for step in steps {
      if !self.is_done(*step).await? {
        left.push(*step);
      }
    }
    if left.is_empty() {
      return Ok(());
    }
    if self.is_new_database().await? {
      for step in left {
        self.record(step, Vec::new()).await?;
      }
      return Ok(());
    }
    info!("Upgrading the database to 3.0...");
    for step in left {
      let res = match step {
        Step::Backup => self.backup().await,
        Step::ServerRules => self.server_rules().await,
        Step::Jobs => self.jobs().await,
        Step::Alerters => self.alerters().await,
        Step::OpenAlerts => self.open_alerts().await,
        Step::OnboardingKeys => self.onboarding_keys().await,
        Step::Summary => self.summary().await,
      };
      res.with_context(|| {
        format!("The step '{}' of the upgrade failed", step.id())
      })?;
      info!("Finished '{}'", step.id());
    }
    info!("Upgraded the database to 3.0");
    Ok(())
  }

  fn collection(&self, name: &str) -> Collection<Document> {
    self.db.db.collection(name)
  }

  /// The documents matching the filter, sorted by `sort`.
  async fn find(
    &self,
    collection: &str,
    filter: Document,
    sort: &str,
  ) -> anyhow::Result<Vec<Document>> {
    async {
      self
        .collection(collection)
        .find(filter)
        .sort(doc! { sort: 1 })
        .await?
        .try_collect()
        .await
    }
    .await
    .with_context(|| format!("Failed to read from {collection}"))
  }

  /// Nothing to convert, nor worth a backup: Core just created it.
  async fn is_new_database(&self) -> anyhow::Result<bool> {
    for collection in ["User", "Server"] {
      if self
        .collection(collection)
        .find_one(doc! {})
        .await
        .with_context(|| format!("Failed to read from {collection}"))?
        .is_some()
      {
        return Ok(false);
      }
    }
    Ok(true)
  }

  async fn is_done(&self, step: Step) -> anyhow::Result<bool> {
    let done = self
      .db
      .upgrades
      .find_one(doc! { "_id": step.id(), "ts": { "$exists": true } })
      .await
      .context("Failed to read which upgrade steps are done")?;
    Ok(done.is_some())
  }

  /// Keeps the notes for the summary. Called before the changes they
  /// are about: a step which stops half way finds only the rest to
  /// change when it runs again. A note kept twice counts once.
  async fn keep_notes(
    &self,
    step: Step,
    notes: Vec<Document>,
  ) -> anyhow::Result<()> {
    if notes.is_empty() {
      return Ok(());
    }
    self
      .db
      .upgrades
      .update_one(
        doc! { "_id": step.id() },
        doc! { "$addToSet": { "notes": { "$each": notes } } },
      )
      .upsert(true)
      .await
      .context("Failed to keep what the upgrade step changes")?;
    Ok(())
  }

  /// Records the step as done.
  async fn record(
    &self,
    step: Step,
    notes: Vec<Document>,
  ) -> anyhow::Result<()> {
    let mut update = doc! { "$set": { "ts": komodo_timestamp() } };
    if !notes.is_empty() {
      update
        .insert("$addToSet", doc! { "notes": { "$each": notes } });
    }
    self
      .db
      .upgrades
      .update_one(doc! { "_id": step.id() }, update)
      .upsert(true)
      .await
      .context("Failed to record the upgrade step as done")?;
    Ok(())
  }

  async fn backup(&self) -> anyhow::Result<()> {
    let folder = async {
      // Not created here: a folder which isn't there is most likely a
      // volume which isn't mounted, and the backup would be lost with
      // the container.
      let found = tokio::fs::metadata(self.backups_folder)
        .await
        .context("The backups folder can't be opened")?;
      if !found.is_dir() {
        return Err(anyhow!("The backups folder is not a folder"));
      }
      let folder = free_backup_folder(self.backups_folder).await?;
      utils::backup_to(
        &self.db.db,
        &folder,
        // A copy of its own: each nightly backup overwrites the one
        // they share.
        &folder.join("Stats.gz"),
      )
      .await?;
      Ok(folder)
    }
    .await
    .with_context(|| {
      format!(
        "Core backs up the database before it upgrades it, and could not write the backup to {:?}. Nothing was changed. Make sure this folder ('backups_folder', KOMODO_BACKUPS_FOLDER) exists, has space left and that Core can write to it, then start Core again",
        self.backups_folder
      )
    })?;
    let notes = vec![note(
      "The database as it was before is backed up in",
      folder.display().to_string(),
    )];
    self.record(Step::Backup, notes).await
  }

  /// Gives every server its rule for disk alerts, from the settings
  /// 2.4 had. One which has a rule keeps it.
  async fn server_rules(&self) -> anyhow::Result<()> {
    let servers = self
      .find(
        "Server",
        doc! {
          "config": { "$type": "object" },
          "config.disk_alerts": { "$exists": false },
        },
        "name",
      )
      .await?;
    let mut notes = Vec::new();
    let mut rules = Vec::new();
    for server in &servers {
      let name = server.get_str("name").unwrap_or_default();
      let config = server.get_document("config")?;
      let (rule, old) = disk_rule(config);
      notes.push(disk_rule_note(name, &rule, old));
      rules.push((server.get("_id"), to_bson(&rule)?));
    }
    self.keep_notes(Step::ServerRules, notes).await?;
    for (id, rule) in rules {
      self
        .collection("Server")
        .update_one(
          doc! { "_id": id, "config.disk_alerts": { "$exists": false } },
          doc! { "$set": { "config.disk_alerts": rule } },
        )
        .await
        .context("Failed to set the disk alerts of a server")?;
    }
    self.record(Step::ServerRules, Vec::new()).await
  }

  /// Takes on / off and the time of the fixed jobs from the
  /// Procedures which ran them.
  async fn jobs(&self) -> anyhow::Result<()> {
    let settings = self.collection("MonitorSettings");
    let stored = settings
      .find_one(doc! { "_id": MONITOR_SETTINGS_ID })
      .await
      .context("Failed to read the settings")?
      .unwrap_or_default();
    let defaults = MonitorSettings::default();
    let mut notes = Vec::new();
    let mut set = Document::new();
    for (job, default) in [
      (&ROTATE_SERVER_KEYS, defaults.rotate_server_keys),
      (&BACKUP_DATABASE, defaults.backup_database),
    ] {
      if stored.contains_key(job.field) {
        continue;
      }
      let procedure = self
        .collection("Procedure")
        .find_one(doc! { "name": job.procedure })
        .await
        .context("Failed to read from Procedure")?;
      let config = procedure
        .as_ref()
        .and_then(|procedure| procedure.get_document("config").ok());
      let (job_settings, remark) = match config {
        Some(config) => {
          job_settings(config, default, &self.timezone, self.now)
        }
        None => {
          let remark = format!(
            "the default: there is no Procedure '{}'",
            job.procedure
          );
          (default, remark)
        }
      };
      let mut line = if job_settings.enabled {
        format!("{} daily at {}", job.label, job_settings.time)
      } else {
        format!("{} is off", job.label)
      };
      if !remark.is_empty() {
        line.push_str(&format!(" ({remark})"));
      }
      notes.push(note(&line, ""));
      if let Some(config) = config
        && job_settings.enabled
        && runs_more_than(config, job.execution)
      {
        notes.push(note(
          "Procedures which also ran something else, which no longer runs",
          job.procedure,
        ));
      }
      set.insert(job.field, to_bson(&job_settings)?);
    }
    self.keep_notes(Step::Jobs, notes).await?;
    if !set.is_empty() {
      settings
        .update_one(
          doc! { "_id": MONITOR_SETTINGS_ID },
          doc! { "$set": set },
        )
        .upsert(true)
        .await
        .context("Failed to set the jobs")?;
    }
    self.record(Step::Jobs, Vec::new()).await
  }

  /// Limits the alert destinations to servers, and switches those off
  /// which were only for something else: without a filter left they
  /// would send everything.
  async fn alerters(&self) -> anyhow::Result<()> {
    let mut notes = Vec::new();
    let mut changes = Vec::new();
    for alerter in
      self.find("Alerter", Document::new(), "name").await?
    {
      let Ok(config) = alerter.get_document("config") else {
        continue;
      };
      let (set, change) = alerter_changes(config);
      if set.is_empty() {
        continue;
      }
      let name = alerter.get_str("name").unwrap_or_default();
      notes.extend(change.map(|title| note(title, name)));
      changes.push((alerter.get("_id").cloned(), set));
    }
    self.keep_notes(Step::Alerters, notes).await?;
    for (id, set) in changes {
      self
        .collection("Alerter")
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
        .context("Failed to convert an alert destination")?;
    }
    self.record(Step::Alerters, Vec::new()).await
  }

  /// Resolves the open alerts nothing would resolve any more.
  async fn open_alerts(&self) -> anyhow::Result<()> {
    let filter = doc! {
      "resolved": false,
      "data.type": { "$ne": "ServerDisk" },
    };
    let alerts = self.collection("Alert");
    let kinds = alerts
      .distinct("data.type", filter.clone())
      .await
      .context("Failed to read the open alerts")?;
    let notes = kinds
      .iter()
      .filter_map(Bson::as_str)
      .map(|kind| {
        note(
          "Open alerts marked resolved, as Komodo no longer checks for them",
          kind,
        )
      })
      .collect();
    self.keep_notes(Step::OpenAlerts, notes).await?;
    alerts
      .update_many(
        filter,
        doc! { "$set": {
          "resolved": true,
          "resolved_ts": self.now.as_millisecond(),
        } },
      )
      .await
      .context("Failed to resolve the open alerts")?;
    self.record(Step::OpenAlerts, Vec::new()).await
  }

  /// Switches the old keys for adding servers off: some never expire,
  /// and no page lists them any more.
  async fn onboarding_keys(&self) -> anyhow::Result<()> {
    let filter = doc! { "enabled": true };
    let notes = self
      .find("OnboardingKey", filter.clone(), "name")
      .await?
      .iter()
      .map(|key| {
        let name = match key.get_str("name") {
          Ok(name) if !name.is_empty() => name,
          _ => "(without a name)",
        };
        note(
          "Keys for adding servers switched off (connected servers stay connected)",
          name,
        )
      })
      .collect();
    self.keep_notes(Step::OnboardingKeys, notes).await?;
    self
      .collection("OnboardingKey")
      .update_many(filter, doc! { "$set": { "enabled": false } })
      .await
      .context("Failed to switch the onboarding keys off")?;
    self.record(Step::OnboardingKeys, Vec::new()).await
  }

  /// Tells the admin what changed, in one Update.
  async fn summary(&self) -> anyhow::Result<()> {
    // The id is kept first, so an Update which was written just before
    // Core stopped is found, not written again.
    let record = self
      .db
      .upgrades
      .find_one_and_update(
        doc! { "_id": Step::Summary.id() },
        doc! { "$setOnInsert": { "update_id": ObjectId::new() } },
      )
      .upsert(true)
      .return_document(ReturnDocument::After)
      .await
      .context("Failed to keep the id of the summary")?
      .context("The id of the summary was not kept")?;
    let id = record.get_object_id("update_id")?;
    let written = self
      .collection("Update")
      .find_one(doc! { "_id": id })
      .await
      .context("Failed to read from Update")?
      .is_some();
    if !written {
      let ts = komodo_timestamp();
      let update = Update {
        id: id.to_hex(),
        operation: Operation::UpgradeDatabase,
        target: ResourceTarget::system(),
        operator: system_user().id.clone(),
        start_ts: ts,
        end_ts: Some(ts),
        status: UpdateStatus::Complete,
        success: true,
        logs: vec![Log::simple(
          "Upgrade to 3.0",
          self.summary_text().await?,
        )],
        ..Default::default()
      };
      insert_update(&self.db.updates, update).await?;
    }
    self.record(Step::Summary, Vec::new()).await
  }

  async fn summary_text(&self) -> anyhow::Result<String> {
    let mut notes = Vec::new();
    for step in STEPS {
      let record = self
        .db
        .upgrades
        .find_one(doc! { "_id": step.id() })
        .await
        .context("Failed to read what the upgrade changed")?
        .unwrap_or_default();
      if let Ok(kept) = record.get_array("notes") {
        notes
          .extend(kept.iter().filter_map(Bson::as_document).cloned());
      }
    }
    for collection in ["Procedure", "Action"] {
      let filter = doc! {
        "name": { "$nin": [
          ROTATE_SERVER_KEYS.procedure,
          BACKUP_DATABASE.procedure,
        ] },
        "$or": [
          {
            "config.schedule": { "$exists": true, "$ne": "" },
            "config.schedule_enabled": { "$ne": false },
          },
          { "config.run_at_startup": true },
        ],
      };
      for resource in self.find(collection, filter, "name").await? {
        notes.push(note(
          &format!("{collection}s which no longer run by themselves"),
          resource.get_str("name").unwrap_or_default(),
        ));
      }
    }
    notes.extend(self.account_notes().await?);
    Ok(render(&notes))
  }

  async fn account_notes(&self) -> anyhow::Result<Vec<Document>> {
    let users =
      self.find("User", Document::new(), "username").await?;
    let accounts =
      users.iter().map(Account::from_document).collect::<Vec<_>>();
    let log_ins = who_can_log_in(&accounts);
    let mut notes = Vec::new();
    for (log_in, title) in [
      (LogIn::Yes, "Accounts which can log in"),
      (
        LogIn::NeedsPassword,
        "Accounts which can log in once they have a password, set with 'core set-password <username>' (logins through GitHub, Google and OIDC are gone)",
      ),
    ] {
      for (user, _) in
        users.iter().zip(&log_ins).filter(|(_, is)| **is == log_in)
      {
        notes.push(note(
          title,
          user.get_str("username").unwrap_or_default(),
        ));
      }
    }
    if log_ins.contains(&LogIn::No) {
      notes.push(note(
        "Every other account is kept in the database, but can't log in",
        "",
      ));
    }
    if !log_ins.contains(&LogIn::Yes) {
      warn!(
        "No admin account has a password, so nobody can log in. Set one with 'core set-password <username>'"
      );
    }
    Ok(notes)
  }
}

/// The folder for the backup, which doesn't exist (any more): what a
/// failed try left of one is removed. Any other folder with the name
/// is kept, a complete backup above all, and the next name taken. It
/// may be older than the database is now: 2.4 can have run again in
/// between, on a restored database.
async fn free_backup_folder(
  backups_folder: &Path,
) -> anyhow::Result<PathBuf> {
  let mut name = BACKUP_NAME.to_string();
  for number in 2.. {
    let path = backups_folder.join(&name);
    if !tokio::fs::try_exists(&path).await? {
      return Ok(path);
    }
    let failed = BackupFolder::read(path.clone()).await.failed();
    if failed {
      tokio::fs::remove_dir_all(&path).await.with_context(|| {
        format!("Failed to remove the unfinished backup {path:?}")
      })?;
      return Ok(path);
    }
    // Stopped before it was marked as started. Only removes an empty
    // folder.
    if tokio::fs::remove_dir(&path).await.is_ok() {
      return Ok(path);
    }
    name = format!("{BACKUP_NAME}-{number}");
  }
  unreachable!("there is always a next number")
}

/// The notes as lines, those with the same title on one.
fn render(notes: &[Document]) -> String {
  let mut lines: Vec<(&str, Vec<&str>)> = Vec::new();
  for note in notes {
    let title = note.get_str("title").unwrap_or_default();
    let item = note.get_str("item").unwrap_or_default();
    let index = lines
      .iter()
      .position(|(other, _)| *other == title)
      .unwrap_or_else(|| {
        lines.push((title, Vec::new()));
        lines.len() - 1
      });
    if !item.is_empty() {
      lines[index].1.push(item);
    }
  }
  lines
    .into_iter()
    .map(|(title, items)| match items.as_slice() {
      [] => format!("{title}.\n"),
      items => format!("{title}: {}\n", items.join(", ")),
    })
    .collect()
}

/// The rule for the disk alerts of a server with this 2.4 config. With
/// the old limits when 3.0 refuses them, so the rule has others:
/// - a limit above 100 becomes 100,
/// - a warning limit which isn't below the critical one goes to one
///   below it,
/// - and if that is still no use, the server follows the global limits.
fn disk_rule(
  config: &Document,
) -> (DiskAlertRule, Option<DiskLimits>) {
  if !config.get_bool("send_disk_alerts").unwrap_or(true) {
    return (DiskAlertRule::Off, None);
  }
  let limit = |field: &str, default: f64| match config.get(field) {
    None => default,
    Some(Bson::Double(limit)) => *limit,
    Some(Bson::Int32(limit)) => f64::from(*limit),
    Some(Bson::Int64(limit)) => *limit as f64,
    // Refused below.
    Some(_) => f64::NAN,
  };
  // Not DiskLimits::default(): these are the defaults 2.4 had.
  let old = DiskLimits {
    warning: limit("disk_warning", 75.0),
    critical: limit("disk_critical", 95.0),
  };
  if old.warning == 75.0 && old.critical == 95.0 {
    return (DiskAlertRule::Global, None);
  }
  if old.validate().is_ok() {
    return (DiskAlertRule::Custom(old), None);
  }
  // Not `min`, which would take the 100 for a NaN.
  let at_most_100 =
    |limit: f64| if limit > 100.0 { 100.0 } else { limit };
  let critical = at_most_100(old.critical);
  let mut warning = at_most_100(old.warning);
  if warning >= critical {
    warning = critical - 1.0;
  }
  let limits = DiskLimits { warning, critical };
  let rule = match limits.validate() {
    Ok(()) => DiskAlertRule::Custom(limits),
    Err(_) => DiskAlertRule::Global,
  };
  (rule, Some(old))
}

fn disk_rule_note(
  name: &str,
  rule: &DiskAlertRule,
  old: Option<DiskLimits>,
) -> Document {
  let limits = |DiskLimits { warning, critical }: &DiskLimits| {
    format!("{warning} / {critical} %")
  };
  if let Some(old) = old {
    let new = match rule {
      DiskAlertRule::Custom(new) => limits(new),
      _ => String::from("the global limits"),
    };
    return note(
      "Disk alerts with other limits than before, which weren't valid",
      format!("{name} (from {} to {new})", limits(&old)),
    );
  }
  match rule {
    DiskAlertRule::Global => {
      note("Disk alerts with the global limits", name)
    }
    DiskAlertRule::Custom(own) => note(
      "Disk alerts with limits of their own",
      format!("{name} ({})", limits(own)),
    ),
    DiskAlertRule::Off => note("Disk alerts off", name),
  }
}

/// A fixed job, and the Procedure 2.4 created for it.
struct Job {
  /// The field of the MonitorSettings.
  field: &'static str,
  label: &'static str,
  procedure: &'static str,
  execution: &'static str,
}

const ROTATE_SERVER_KEYS: Job = Job {
  field: "rotate_server_keys",
  label: "Rotating the server keys",
  procedure: "Rotate Server Keys",
  execution: "RotateAllServerKeys",
};

const BACKUP_DATABASE: Job = Job {
  field: "backup_database",
  label: "Backing up the database",
  procedure: "Backup Core Database",
  execution: "BackupCoreDatabase",
};

/// The settings of a job whose Procedure had this config, and what to
/// say about its time. `default` gives the time where the schedule has
/// none that fits.
fn job_settings(
  config: &Document,
  default: JobSettings,
  timezone: &TimeZone,
  now: Timestamp,
) -> (JobSettings, String) {
  let text =
    |field: &str| config.get_str(field).unwrap_or_default().trim();
  let schedule = text("schedule");
  if schedule.is_empty() {
    let off = JobSettings {
      enabled: false,
      ..default
    };
    return (off, String::from("its Procedure had no schedule"));
  }
  let settings = |time| JobSettings {
    enabled: config.get_bool("schedule_enabled").unwrap_or(true),
    time,
  };
  let Some(time) = daily_time(text("schedule_format"), schedule)
  else {
    return (
      settings(default.time),
      format!(
        "the default time: the schedule of its Procedure, '{schedule}', isn't once a day at a fixed time"
      ),
    );
  };
  let zone = text("schedule_timezone");
  if zone.is_empty() {
    return (settings(time), String::new());
  }
  match in_timezone(&time, zone, timezone, now) {
    Ok(converted) if converted == time => {
      (settings(time), String::new())
    }
    Ok(converted) => (
      settings(converted),
      format!(
        "in Core's time zone: its Procedure ran at {time} {zone}"
      ),
    ),
    Err(_) => (
      settings(default.time),
      format!(
        "the default time: its Procedure ran at {time} in the unknown time zone '{zone}'"
      ),
    ),
  }
}

/// The `HH:MM` of a schedule which runs once every day.
fn daily_time(format: &str, schedule: &str) -> Option<String> {
  let cron = if format == "Cron" {
    schedule.to_string()
  } else {
    english_to_cron::str_cron_syntax(schedule).ok()?
  };
  let mut fields = cron.split_whitespace().collect::<Vec<_>>();
  if format != "Cron" {
    // It adds the year, which 2.4 left out.
    fields.truncate(6);
  }
  let [second, minute, hour, day, month, weekday] =
    fields.try_into().ok()?;
  let every = |field| matches!(field, "*" | "?" | "*/1");
  if !(every(day) && every(month) && every(weekday)) {
    return None;
  }
  let number = |field: &str| field.parse::<u8>().ok();
  if number(second)? != 0 {
    return None;
  }
  let time = format!("{:02}:{:02}", number(hour)?, number(minute)?);
  parse_time(&time).is_ok().then_some(time)
}

/// What clocks in `to` show at `time` in the time zone named `from`,
/// with the offsets both have `now`: a job has one time for the whole
/// year, also when their summer times differ.
fn in_timezone(
  time: &str,
  from: &str,
  to: &TimeZone,
  now: Timestamp,
) -> anyhow::Result<String> {
  let from = named_timezone(from)?;
  let (hour, minute) = parse_time(time)?;
  let ahead =
    to.to_offset(now).seconds() - from.to_offset(now).seconds();
  let minutes =
    (i32::from(hour) * 60 + i32::from(minute) + ahead.div_euclid(60))
      .rem_euclid(24 * 60);
  Ok(format!("{:02}:{:02}", minutes / 60, minutes % 60))
}

/// Whether the Procedure has other enabled executions than this one.
fn runs_more_than(procedure: &Document, execution: &str) -> bool {
  let enabled = |of: &Document, field: &str| {
    of.get_array(field)
      .into_iter()
      .flatten()
      .filter_map(Bson::as_document)
      .filter(|entry| entry.get_bool("enabled").unwrap_or(true))
      .cloned()
      .collect::<Vec<_>>()
  };
  enabled(procedure, "stages")
    .iter()
    .flat_map(|stage| enabled(stage, "executions"))
    .any(|entry| {
      let kind = entry
        .get_document("execution")
        .and_then(|execution| execution.get_str("type"))
        .unwrap_or_default();
      !matches!(kind, "" | "None" | "Sleep") && kind != execution
    })
}

/// The fields to set on an Alerter with this config, and what the
/// summary says about it, if anything.
fn alerter_changes(
  config: &Document,
) -> (Document, Option<&'static str>) {
  let mut set = Document::new();
  let list = |field: &str| {
    config
      .get_array(field)
      .map(Vec::as_slice)
      .unwrap_or_default()
  };
  let kinds = list("alert_types");
  let mut nothing_left = !kinds.is_empty()
    && !kinds.iter().any(|kind| kind.as_str() == Some("ServerDisk"));
  let mut fewer_resources = false;
  for field in ["resources", "except_resources"] {
    let targets = list(field);
    let servers = targets
      .iter()
      .filter(|target| {
        target.as_document().and_then(|t| t.get_str("type").ok())
          == Some("Server")
      })
      .cloned()
      .collect::<Vec<_>>();
    if servers.len() == targets.len() {
      continue;
    }
    if field == "resources" {
      fewer_resources = true;
      nothing_left |= servers.is_empty();
    }
    set.insert(field, servers);
  }
  let enabled = config.get_bool("enabled").unwrap_or_default();
  if nothing_left && enabled {
    set.insert("enabled", false);
  }
  let change = if !enabled {
    None
  } else if nothing_left {
    Some(
      "Alert destinations switched off, as they were only for alerts or resources Komodo no longer has",
    )
  } else if fewer_resources {
    Some("Alert destinations now limited to their servers")
  } else {
    None
  };
  // The fields are those of the config.
  let set = set
    .into_iter()
    .map(|(field, value)| (format!("config.{field}"), value))
    .collect();
  (set, change)
}

#[cfg(test)]
mod tests {
  use std::collections::HashMap;

  use super::*;
  use crate::helpers::{
    index_use::live_database, update::read_update,
  };

  const COMPARED: [&str; 6] = [
    "Alert",
    "Alerter",
    "OnboardingKey",
    "Server",
    "Stats",
    "User",
  ];

  /// A temporary directory, removed on drop.
  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "komodo_core_upgrade_test_{}_{name}",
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

  fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
  }

  /// An empty database as Core opens it, with its backups folder.
  async fn database(name: &str) -> (database::Client, TestDir) {
    crate::encryption::init_test_keys();
    let db = live_database(&format!("upgrade_{name}")).await;
    let db = database::Client::from_database(db).await.unwrap();
    (db, TestDir::new(name))
  }

  fn upgrade<'a>(
    db: &'a database::Client,
    backups_folder: &'a Path,
  ) -> Upgrade<'a> {
    Upgrade {
      db,
      backups_folder,
      timezone: TimeZone::UTC,
      now: at("2027-01-05T12:00:00Z"),
    }
  }

  async fn insert(
    db: &database::Client,
    collection: &str,
    document: Document,
  ) {
    db.db
      .collection(collection)
      .insert_one(document)
      .await
      .unwrap();
  }

  /// Every document of every collection which has any.
  async fn contents(
    db: &database::Client,
  ) -> HashMap<String, Vec<Document>> {
    let mut contents = HashMap::new();
    for name in db.db.list_collection_names().await.unwrap() {
      let documents: Vec<Document> = db
        .db
        .collection(&name)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
      if !documents.is_empty() {
        contents.insert(name, documents);
      }
    }
    contents
  }

  async fn named(
    db: &database::Client,
    collection: &str,
    name: &str,
  ) -> Document {
    db.db
      .collection::<Document>(collection)
      .find_one(doc! { "name": name })
      .await
      .unwrap()
      .unwrap()
  }

  /// The text of the one summary.
  async fn summary(db: &database::Client) -> String {
    let mut updates = contents(db).await.remove("Update").unwrap();
    updates.retain(|update| {
      update.get_str("operation") == Ok("UpgradeDatabase")
    });
    assert_eq!(updates.len(), 1);
    let update = updates.remove(0);
    // Encrypted as every other.
    assert!(!format!("{update:?}").contains("backed up"));
    let update = read_update(update).await.unwrap();
    assert!(update.success);
    assert_eq!(update.status, UpdateStatus::Complete);
    update.logs[0].stdout.clone()
  }

  fn procedure(
    name: &str,
    execution: &str,
    schedule: &str,
  ) -> Document {
    doc! {
      "name": name,
      "config": {
        "stages": [{
          "name": "Stage 1",
          "enabled": true,
          "executions": [{
            "execution": { "type": execution, "params": {} },
            "enabled": true,
          }],
        }],
        "schedule_format": "English",
        "schedule": schedule,
        "schedule_enabled": true,
        "schedule_timezone": "",
      },
    }
  }

  /// A 2.4 database with something for every step.
  async fn fill(db: &database::Client) {
    let server = |name: &str, send: bool, warning: f64, critical| {
      doc! {
        "name": name,
        "config": {
          "address": "https://server:8120",
          "send_disk_alerts": send,
          "send_cpu_alerts": true,
          "disk_warning": warning,
          "disk_critical": critical,
        },
        "info": { "public_key": format!("key-{name}") },
      }
    };
    for server in [
      server("defaults", true, 75.0, 95.0),
      server("off", false, 75.0, 95.0),
      server("own", true, 80.0, 90.0),
      server("swapped", true, 95.0, 75.0),
    ] {
      insert(db, "Server", server).await;
    }
    for user in [
      doc! {
        "username": "boss", "enabled": true,
        "admin": true, "super_admin": true,
        "config": { "type": "Local", "data": { "password": "hash" } },
      },
      doc! {
        "username": "github", "enabled": true,
        "admin": true, "super_admin": true,
        "config": { "type": "External", "data": { "provider_id": "github" } },
      },
      doc! {
        "username": "bot", "enabled": true,
        "admin": true, "super_admin": true,
        "config": { "type": "Service", "data": { "description": "" } },
      },
    ] {
      insert(db, "User", user).await;
    }
    let mut rotate = procedure(
      "Rotate Server Keys",
      "RotateAllServerKeys",
      "Every day at 06:00",
    );
    rotate
      .get_document_mut("config")
      .unwrap()
      .insert("schedule_enabled", false);
    let mut unscheduled = procedure("By hand", "RunBuild", "");
    unscheduled.insert("description", "never on a schedule");
    for procedure in [
      rotate,
      unscheduled,
      procedure(
        "Backup Core Database",
        "BackupCoreDatabase",
        "Every day at 02:30",
      ),
      procedure(
        "Global Auto Update",
        "GlobalAutoUpdate",
        "Every day at 03:00",
      ),
    ] {
      insert(db, "Procedure", procedure).await;
    }
    for (name, schedule, at_startup) in [
      ("Report", "Every Monday at 09:00", false),
      ("Warm up", "", true),
      ("Manual", "", false),
    ] {
      insert(
        db,
        "Action",
        doc! { "name": name, "config": {
          "schedule": schedule,
          "schedule_enabled": true,
          "run_at_startup": at_startup,
        } },
      )
      .await;
    }
    for (name, kinds, resources) in [
      ("all", vec![], vec![]),
      ("builds", vec!["BuildFailed"], vec![]),
      ("disks", vec!["BuildFailed", "ServerDisk"], vec!["Server"]),
      ("mixed", vec![], vec!["Server", "Stack"]),
      ("stacks", vec![], vec!["Stack"]),
    ] {
      let targets = resources
        .iter()
        .map(|kind| doc! { "type": *kind, "id": "1" })
        .collect::<Vec<_>>();
      insert(
        db,
        "Alerter",
        doc! { "name": name, "config": {
          "enabled": true,
          "endpoint": { "type": "Slack", "params": { "url": "https://slack" } },
          "alert_types": kinds,
          "resources": targets,
          "except_resources": [
            { "type": "Build", "id": "2" },
            { "type": "Server", "id": "3" },
          ],
        } },
      )
      .await;
    }
    for (kind, resolved) in [
      ("ServerDisk", false),
      ("ServerCpu", false),
      ("StackStateChange", false),
      ("ServerCpu", true),
    ] {
      insert(
        db,
        "Alert",
        doc! {
          "ts": 1_700_000_000_000i64,
          "resolved": resolved,
          "resolved_ts": resolved.then_some(1_700_000_000_001i64),
          "data": { "type": kind, "data": { "name": "own" } },
        },
      )
      .await;
    }
    for (name, enabled) in
      [("first", true), ("", true), ("old", false)]
    {
      insert(
        db,
        "OnboardingKey",
        doc! {
          "public_key": format!("public-{name}"),
          "name": name,
          "enabled": enabled,
          "expires": 0i64,
        },
      )
      .await;
    }
    insert(
      db,
      "Update",
      doc! {
        "operation": "DeployStack",
        "start_ts": 1_700_000_000_000i64,
        "status": "Complete",
        "success": true,
        "operator": "someone",
        "target": { "type": "Stack", "id": "1" },
        "logs": [{ "stage": "Deploy", "stdout": "text" }],
      },
    )
    .await;
    for ts in 0..3i64 {
      insert(db, "Stats", doc! { "ts": ts, "sid": "1" }).await;
    }
    for collection in ["Stack", "Build", "Deployment", "Repo", "Tag"]
    {
      insert(
        db,
        collection,
        doc! { "name": "kept", "config": { "schedule": "x" } },
      )
      .await;
    }
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn servers_get_their_disk_rule() {
    let (db, dir) = database("servers").await;
    fill(&db).await;
    // Edited after an upgrade which was interrupted.
    insert(
      &db,
      "Server",
      doc! { "name": "edited", "config": {
        "send_disk_alerts": false,
        "disk_alerts": { "type": "Global" },
      } },
    )
    .await;
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    for (name, expected) in [
      ("defaults", DiskAlertRule::Global),
      ("off", DiskAlertRule::Off),
      ("edited", DiskAlertRule::Global),
      (
        "own",
        DiskAlertRule::Custom(DiskLimits {
          warning: 80.0,
          critical: 90.0,
        }),
      ),
      (
        "swapped",
        DiskAlertRule::Custom(DiskLimits {
          warning: 74.0,
          critical: 75.0,
        }),
      ),
    ] {
      let server = named(&db, "Server", name).await;
      let config = server.get_document("config").unwrap();
      assert_eq!(
        config.get("disk_alerts"),
        Some(&to_bson(&expected).unwrap()),
        "{name}"
      );
      // The old settings stay.
      assert!(config.contains_key("send_disk_alerts"), "{name}");
    }
    // As the monitoring reads it.
    let typed = db
      .servers
      .find_one(doc! { "name": "own" })
      .await
      .unwrap()
      .unwrap();
    assert!(matches!(
      typed.config.disk_alerts,
      DiskAlertRule::Custom(_)
    ));
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn jobs_take_over_from_the_procedures() {
    let (db, dir) = database("jobs").await;
    fill(&db).await;
    // The disk limits an admin set stay.
    insert(
      &db,
      "MonitorSettings",
      doc! {
        "_id": MONITOR_SETTINGS_ID,
        "disk": { "warning": 60.0, "critical": 80.0 },
      },
    )
    .await;
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    let settings = db
      .settings
      .find_one(doc! { "_id": MONITOR_SETTINGS_ID })
      .await
      .unwrap()
      .unwrap();
    let job = |enabled, time: &str| JobSettings {
      enabled,
      time: time.to_string(),
    };
    assert_eq!(settings.rotate_server_keys, job(false, "06:00"));
    assert_eq!(settings.backup_database, job(true, "02:30"));
    assert_eq!(settings.disk.warning, 60.0);
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn alerters_are_limited_to_servers() {
    let (db, dir) = database("alerters").await;
    fill(&db).await;
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    let server = |id: &str| doc! { "type": "Server", "id": id };
    for (name, enabled, resources) in [
      ("all", true, vec![]),
      ("builds", false, vec![]),
      ("disks", true, vec![server("1")]),
      ("mixed", true, vec![server("1")]),
      ("stacks", false, vec![]),
    ] {
      let alerter = named(&db, "Alerter", name).await;
      let config = alerter.get_document("config").unwrap();
      assert_eq!(config.get_bool("enabled"), Ok(enabled), "{name}");
      assert_eq!(
        config.get("resources"),
        Some(&Bson::from(resources)),
        "{name}"
      );
      assert_eq!(
        config.get("except_resources"),
        Some(&Bson::from(vec![server("3")])),
        "{name}"
      );
      let url = config
        .get_document("endpoint")
        .and_then(|endpoint| endpoint.get_document("params"))
        .and_then(|params| params.get_str("url"));
      assert_eq!(url, Ok("https://slack"));
    }
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn open_alerts_and_onboarding_keys_are_closed() {
    let (db, dir) = database("closed").await;
    fill(&db).await;
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    let now = at("2027-01-05T12:00:00Z").as_millisecond();
    let contents = contents(&db).await;
    let alerts = contents["Alert"]
      .iter()
      .map(|alert| {
        (
          alert.get_bool("resolved").unwrap(),
          alert.get_i64("resolved_ts").ok(),
        )
      })
      .collect::<Vec<_>>();
    assert_eq!(
      alerts,
      [
        (false, None),
        (true, Some(now)),
        (true, Some(now)),
        (true, Some(1_700_000_000_001)),
      ]
    );
    assert_eq!(contents["OnboardingKey"].len(), 3);
    for key in &contents["OnboardingKey"] {
      assert_eq!(key.get_bool("enabled"), Ok(false));
    }
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn the_summary_names_what_changed() {
    let (db, dir) = database("summary").await;
    fill(&db).await;
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    let backup = dir.0.join(BACKUP_NAME);
    let expected = format!(
      "\
The database as it was before is backed up in: {}
Disk alerts with the global limits: defaults
Disk alerts off: off
Disk alerts with limits of their own: own (80 / 90 %)
Disk alerts with other limits than before, which weren't valid: swapped (from 95 / 75 % to 74 / 75 %)
Rotating the server keys is off.
Backing up the database daily at 02:30.
Alert destinations switched off, as they were only for alerts or resources Komodo no longer has: builds, stacks
Alert destinations now limited to their servers: mixed
Open alerts marked resolved, as Komodo no longer checks for them: ServerCpu, StackStateChange
Keys for adding servers switched off (connected servers stay connected): (without a name), first
Procedures which no longer run by themselves: Global Auto Update
Actions which no longer run by themselves: Report, Warm up
Accounts which can log in: boss
Accounts which can log in once they have a password, set with 'core set-password <username>' (logins through GitHub, Google and OIDC are gone): github
Every other account is kept in the database, but can't log in.
",
      backup.display()
    );
    assert_eq!(summary(&db).await, expected);
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn nothing_else_changes() {
    let (db, dir) = database("nothing_else").await;
    fill(&db).await;
    let before = contents(&db).await;
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    let mut after = contents(&db).await;

    // The backup has all of it, with the stats.
    for (collection, documents) in &before {
      assert!(!documents.is_empty());
      let file = format!("{BACKUP_NAME}/{collection}.gz");
      assert!(dir.0.join(&file).is_file(), "{file}");
    }
    assert!(!dir.0.join("Stats.gz").exists());

    // What was added.
    assert_eq!(after.remove("Upgrade").unwrap().len(), STEPS.len());
    after.remove("MonitorSettings").unwrap();
    let updates = after.get_mut("Update").unwrap();
    assert_eq!(
      updates.pop().unwrap().get_str("operation"),
      Ok("UpgradeDatabase")
    );
    assert_eq!(before.len(), after.len());

    // What was converted, without the fields which were.
    let strip = |collection: &str, document: &Document| {
      let mut document = document.clone();
      let converted: &[&str] = match collection {
        "Server" => &["disk_alerts"],
        "Alerter" => &["enabled", "resources", "except_resources"],
        _ => &[],
      };
      for field in converted {
        document.get_document_mut("config").unwrap().remove(field);
      }
      match collection {
        "Alert" => {
          document.remove("resolved");
          document.remove("resolved_ts");
        }
        "OnboardingKey" => {
          document.remove("enabled");
        }
        _ => {}
      }
      document
    };
    for (collection, before) in &before {
      let after = &after[collection];
      assert_eq!(before.len(), after.len(), "{collection}");
      for (before, after) in before.iter().zip(after) {
        assert_eq!(
          strip(collection, before),
          strip(collection, after),
          "{collection}"
        );
      }
    }
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn running_twice_changes_nothing() {
    let (db, dir) = database("twice").await;
    fill(&db).await;
    let upgrade = upgrade(&db, &dir.0);
    upgrade.run(&STEPS).await.unwrap();
    let after = contents(&db).await;
    upgrade.run(&STEPS).await.unwrap();
    assert_eq!(contents(&db).await, after);

    // Core stopped after each step was finished, but before it was
    // recorded: every one runs again, to the same result.
    db.upgrades
      .update_many(
        doc! { "_id": { "$ne": Step::Backup.id() } },
        doc! { "$unset": { "ts": "" } },
      )
      .await
      .unwrap();
    upgrade.run(&STEPS).await.unwrap();
    let mut again = contents(&db).await;
    let without_ts = |records: Vec<Document>| {
      records
        .into_iter()
        .map(|mut record| {
          assert!(record.remove("ts").is_some());
          record
        })
        .collect::<Vec<_>>()
    };
    let mut after = after;
    assert_eq!(
      without_ts(again.remove("Upgrade").unwrap()),
      without_ts(after.remove("Upgrade").unwrap())
    );
    assert_eq!(again, after);
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn an_interrupted_upgrade_continues() {
    let (whole, whole_dir) = database("whole").await;
    let (db, dir) = database("interrupted").await;
    fill(&whole).await;
    fill(&db).await;
    upgrade(&whole, &whole_dir.0).run(&STEPS).await.unwrap();

    // Stopped half way through the alerters: this one can't be
    // written.
    db.db
      .run_command(doc! {
        "collMod": "Alerter",
        "validator": { "$or": [
          { "name": { "$ne": "mixed" } },
          { "config.resources": { "$size": 2 } },
        ] },
      })
      .await
      .unwrap();
    let e = upgrade(&db, &dir.0).run(&STEPS).await.unwrap_err();
    assert!(e.to_string().contains("3.0.0/alerters"), "{e:#}");
    let enabled = async |name: &str| {
      let alerter = named(&db, "Alerter", name).await;
      alerter
        .get_document("config")
        .unwrap()
        .get_bool("enabled")
        .unwrap()
    };
    assert!(!enabled("builds").await);
    assert!(enabled("stacks").await);
    let done = db
      .upgrades
      .count_documents(doc! { "ts": { "$exists": true } })
      .await
      .unwrap();
    assert_eq!(done, 3);

    db.db
      .run_command(doc! { "collMod": "Alerter", "validator": {} })
      .await
      .unwrap();
    // A backup now would hold a half converted database.
    let backup =
      std::fs::read(dir.0.join(BACKUP_NAME).join("Server.gz"))
        .unwrap();
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    assert_eq!(
      std::fs::read(dir.0.join(BACKUP_NAME).join("Server.gz"))
        .unwrap(),
      backup
    );
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);

    // The same as in one go, and so is the summary.
    let text = |text: String, dir: &TestDir| {
      text.replace(&dir.0.display().to_string(), "")
    };
    assert_eq!(
      text(summary(&db).await, &dir),
      text(summary(&whole).await, &whole_dir)
    );
    let without_ids = |mut contents: HashMap<_, Vec<Document>>| {
      COMPARED.map(|collection| {
        let mut documents = contents.remove(collection).unwrap();
        for document in &mut documents {
          document.remove("_id");
        }
        documents
      })
    };
    assert_eq!(
      without_ids(contents(&db).await),
      without_ids(contents(&whole).await)
    );
    whole.db.drop().await.unwrap();
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn a_backup_that_fails_stops_the_upgrade() {
    let (db, dir) = database("backup_fails").await;
    fill(&db).await;
    let before = contents(&db).await;
    let file = dir.0.join("file");
    std::fs::write(&file, "").unwrap();
    for folder in [
      dir.0.join("missing"),
      file,
      // Can't be written to, not even by the root of a container.
      PathBuf::from("/sys"),
    ] {
      let e = upgrade(&db, &folder).run(&STEPS).await.unwrap_err();
      let e = format!("{e:#}");
      assert!(e.contains(&format!("{folder:?}")), "{e}");
      assert!(e.contains("KOMODO_BACKUPS_FOLDER"), "{e}");
      assert_eq!(contents(&db).await, before);
    }
    assert!(!dir.0.join("missing").exists());
    // The next start tries again.
    upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
    assert!(dir.0.join(BACKUP_NAME).join("COMPLETE").is_file());
    db.db.drop().await.unwrap();
  }

  #[tokio::test]
  async fn only_an_unfinished_backup_is_replaced() {
    let dir = TestDir::new("folders");
    let free = async || {
      let path = free_backup_folder(&dir.0).await.unwrap();
      path.file_name().unwrap().to_str().unwrap().to_string()
    };
    assert_eq!(free().await, "before-3.0.0");
    let first = dir.0.join("before-3.0.0");
    std::fs::create_dir(&first).unwrap();
    assert_eq!(free().await, "before-3.0.0");
    // Failed half way.
    std::fs::create_dir(&first).unwrap();
    std::fs::write(first.join("STARTED"), "").unwrap();
    std::fs::write(first.join("Old.gz"), "").unwrap();
    assert_eq!(free().await, "before-3.0.0");
    assert!(!first.exists());
    // Complete.
    std::fs::create_dir(&first).unwrap();
    std::fs::write(first.join("STARTED"), "").unwrap();
    std::fs::write(first.join("COMPLETE"), "").unwrap();
    assert_eq!(free().await, "before-3.0.0-2");
    assert!(first.join("COMPLETE").is_file());
    // Not a backup.
    let second = dir.0.join("before-3.0.0-2");
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("notes.txt"), "").unwrap();
    assert_eq!(free().await, "before-3.0.0-3");
    assert!(second.join("notes.txt").is_file());
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn a_new_database_is_only_recorded() {
    let (db, dir) = database("new").await;
    // Not even the backups folder has to be there.
    let missing = dir.0.join("missing");
    upgrade(&db, &missing).run(&STEPS).await.unwrap();
    let contents = contents(&db).await;
    assert_eq!(contents.keys().collect::<Vec<_>>(), ["Upgrade"]);
    assert_eq!(contents["Upgrade"].len(), STEPS.len());
    assert!(!missing.exists());

    // What is added from then on is no 2.4 data.
    insert(
      &db,
      "OnboardingKey",
      doc! { "public_key": "new", "enabled": true },
    )
    .await;
    insert(&db, "User", doc! { "username": "admin" }).await;
    upgrade(&db, &missing).run(&STEPS).await.unwrap();
    let key = db.onboarding_keys.find_one(doc! {}).await.unwrap();
    assert!(key.unwrap().enabled);
    db.db.drop().await.unwrap();
  }

  #[test]
  fn limits_3_0_refuses_are_converted() {
    let custom = |warning, critical| {
      DiskAlertRule::Custom(DiskLimits { warning, critical })
    };
    let read = |warning: Bson, critical: Bson| {
      let (rule, old) = disk_rule(&doc! {
        "disk_warning": warning, "disk_critical": critical,
      });
      (rule, old.is_some())
    };
    for (warning, critical, rule, changed) in [
      (75.0, 95.0, DiskAlertRule::Global, false),
      (80.0, 95.0, custom(80.0, 95.0), false),
      (80.0, 101.0, custom(80.0, 100.0), true),
      (150.0, 200.0, custom(99.0, 100.0), true),
      (90.0, 90.0, custom(89.0, 90.0), true),
      (95.0, 75.0, custom(74.0, 75.0), true),
      (0.0, 95.0, DiskAlertRule::Global, true),
      (-1.0, 95.0, DiskAlertRule::Global, true),
      (2.0, 1.0, DiskAlertRule::Global, true),
      (f64::NAN, 95.0, DiskAlertRule::Global, true),
      (75.0, f64::NAN, DiskAlertRule::Global, true),
    ] {
      assert_eq!(
        read(warning.into(), critical.into()),
        (rule, changed),
        "{warning} / {critical}"
      );
    }
    // Numbers as other tools store them, and no number.
    assert_eq!(
      read(Bson::Int32(80), Bson::Int64(90)),
      (custom(80.0, 90.0), false)
    );
    assert_eq!(
      read("80".into(), Bson::Int64(90)),
      (DiskAlertRule::Global, true)
    );
    // The defaults of 2.4.
    assert_eq!(disk_rule(&doc! {}), (DiskAlertRule::Global, None));
  }

  #[test]
  fn daily_schedules_give_their_time() {
    for (format, schedule, expected) in [
      ("English", "Every day at 06:00", Some("06:00")),
      ("English", "Every day at 01:00", Some("01:00")),
      ("English", "every day at 4:30 pm", Some("16:30")),
      ("English", "at 10:00 am", Some("10:00")),
      ("English", "Run every day", Some("00:00")),
      // The default format.
      ("", "Every day at 06:00", Some("06:00")),
      ("Cron", "0 30 2 * * *", Some("02:30")),
      ("Cron", "0 5 23 ? * ?", Some("23:05")),
      ("Cron", "00  00  7  */1  *  *", Some("07:00")),
      ("English", "Every 2 days at 06:00", None),
      ("English", "every Monday at 06:00", None),
      ("English", "2pm and 6pm", None),
      ("English", "every 15 minutes", None),
      ("English", "nonsense", None),
      ("Cron", "30 0 6 * * *", None),
      ("Cron", "0 0 6 * * MON", None),
      ("Cron", "0 0 6 1 * *", None),
      ("Cron", "0 0 */6 * * *", None),
      ("Cron", "0 0 6,18 * * *", None),
      ("Cron", "0 0 25 * * *", None),
      ("Cron", "0 6 * * *", None),
      ("Cron", "Every day at 06:00", None),
    ] {
      assert_eq!(
        daily_time(format, schedule).as_deref(),
        expected,
        "{format} {schedule}"
      );
    }
  }

  #[test]
  fn a_job_keeps_its_moment_in_another_time_zone() {
    let default = MonitorSettings::default().rotate_server_keys;
    let berlin = named_timezone("Europe/Berlin").unwrap();
    let settings = |schedule: &str, zone: &str, now| {
      let config = doc! {
        "schedule_format": "Cron",
        "schedule": schedule,
        "schedule_timezone": zone,
      };
      let (job, remark) =
        job_settings(&config, default.clone(), &berlin, at(now));
      assert_eq!(job.enabled, !schedule.is_empty());
      (job.time, remark)
    };
    let winter = "2027-01-05T12:00:00Z";
    let summer = "2027-07-05T12:00:00Z";
    let two = "0 0 2 * * *";
    assert_eq!(
      settings(two, "", winter),
      ("02:00".into(), "".into())
    );
    // The same offset: nothing to say.
    assert_eq!(
      settings(two, "Europe/Paris", winter),
      ("02:00".into(), "".into())
    );
    let (time, remark) = settings(two, "Asia/Tokyo", winter);
    assert_eq!(time, "18:00");
    assert!(remark.contains("02:00 Asia/Tokyo"), "{remark}");
    assert_eq!(settings(two, "Asia/Tokyo", summer).0, "19:00");
    assert_eq!(settings(two, "Asia/Kolkata", winter).0, "21:30");
    assert_eq!(settings(two, "America/New_York", winter).0, "08:00");
    let (time, remark) = settings(two, "Not/AZone", winter);
    assert_eq!(time, "06:00");
    assert!(remark.contains("Not/AZone"), "{remark}");
    let (time, remark) = settings("0 0 2 * * MON", "", winter);
    assert_eq!(time, "06:00");
    assert!(remark.contains("0 0 2 * * MON"), "{remark}");
    let (time, remark) = settings("", "", winter);
    assert_eq!(time, "06:00");
    assert!(remark.contains("no schedule"), "{remark}");
  }

  #[test]
  fn other_executions_of_a_job_are_noticed() {
    let config = |execution: &str| {
      let procedure = procedure("", execution, "");
      procedure.get_document("config").unwrap().clone()
    };
    let backup = BACKUP_DATABASE.execution;
    assert!(!runs_more_than(&config(backup), backup));
    assert!(!runs_more_than(&config("Sleep"), backup));
    assert!(!runs_more_than(&doc! {}, backup));
    assert!(runs_more_than(&config("RunAction"), backup));
  }
}
