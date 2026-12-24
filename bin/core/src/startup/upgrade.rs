//! Converts the database of a 2.4 Komodo, once, at the first start of
//! 3.0. It adds and converts, and deletes nothing.
//!
//! Each [Step] is recorded in the `Upgrade` collection when it is
//! done, and is safe to repeat: one which stopped half way runs again
//! at the next start, and leaves alone what it converted before.
//!
//! Two Cores started together don't both do it, see [claim].
//!
//! Works on the raw documents. Most of what it reads belongs to
//! features 3.0 doesn't have, nor types for.

use std::{
  collections::HashMap,
  io::ErrorKind,
  path::{Path, PathBuf},
  time::Duration,
};

use anyhow::{Context as _, anyhow};
use database::{
  MONITOR_SETTINGS_ID,
  bson::{Bson, Document, doc, oid::ObjectId, to_bson},
  mungos::mongodb::{Collection, Database, options::ReturnDocument},
  utils,
};
use futures_util::TryStreamExt as _;
use jiff::{Timestamp, tz::TimeZone};
use tegu_client::entities::{
  Operation, ResourceTarget,
  monitor_settings::{
    DiskAlertRule, DiskLimits, JobSettings, MonitorSettings,
  },
  tegu_timestamp,
  update::{Log, Update, UpdateStatus},
  user::system_user,
};

use crate::{
  auth::accounts::{Account, LogIn, who_can_log_in},
  config::{self, core_config},
  encryption::{self, ALERTER_ENDPOINT_URL},
  helpers::{timezone::named_timezone, update::insert_update},
  jobs::{job_timezone, parse_time},
  state::db_client,
};

mod addresses;
mod claim;

use addresses::{References, has_references};
use claim::Claim;

/// The name of the backup in the backups folder. Not a date, so
/// pruning never takes it for one of the nightly backups.
const BACKUP_NAME: &str = "before-3.0.0";

/// The backup has this name, with an id added, until it is finished.
/// So whatever has the [BACKUP_NAME] is complete, and two Cores never
/// write to the same folder.
const UNFINISHED_BACKUP_NAME: &str = "before-3.0.0.unfinished-";

/// How long a Core waits for one which stopped during the upgrade.
const CLAIM_LOST_AFTER: Duration = Duration::from_secs(30);

/// Must run after [crate::encryption::init], which the texts of the
/// summary need, and before anything reads servers, alerters or the
/// jobs.
pub async fn upgrade_to_v3() -> anyhow::Result<()> {
  Upgrade {
    db: db_client(),
    backups_folder: &core_config().backups_folder,
    timezone: job_timezone(),
    now: Timestamp::now(),
    config_secrets: config::old_secrets,
    claim: Claim::new(db_client().upgrades.clone(), CLAIM_LOST_AFTER),
  }
  .run(&STEPS)
  .await
}

/// Whether 3.0 has used the database, so its upgrade has begun or was
/// not needed. The backup from before the upgrade is not of 3.0.
pub async fn is_of_v3(db: &Database) -> anyhow::Result<bool> {
  is_done(&db.collection("Upgrade"), Step::Backup).await
}

async fn is_done(
  upgrades: &Collection<Document>,
  step: Step,
) -> anyhow::Result<bool> {
  let done = upgrades
    .find_one(doc! { "_id": step.id(), "ts": { "$exists": true } })
    .await
    .context("Failed to read which upgrade steps are done")?;
  Ok(done.is_some())
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
  Backup,
  ServerRules,
  Jobs,
  Alerters,
  AlertAddresses,
  OpenAlerts,
  OnboardingKeys,
  Summary,
}

/// In the order they run.
const STEPS: [Step; 8] = [
  Step::Backup,
  Step::ServerRules,
  Step::Jobs,
  Step::Alerters,
  Step::AlertAddresses,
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
      Step::AlertAddresses => "3.0.0/alert-addresses",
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
  /// Reads the `secrets` of 2.4's config files.
  config_secrets: fn() -> anyhow::Result<HashMap<String, String>>,
  claim: Claim,
}

impl Upgrade<'_> {
  async fn run(&self, steps: &[Step]) -> anyhow::Result<()> {
    if self.steps_left(steps).await?.is_empty() {
      return Ok(());
    }
    let kept_alive = self.claim.take().await?;
    let res = self.run_claimed(steps).await;
    drop(kept_alive);
    self.claim.release().await;
    res
  }

  async fn steps_left(
    &self,
    steps: &[Step],
  ) -> anyhow::Result<Vec<Step>> {
    let mut left = Vec::new();
    for step in steps {
      if !is_done(&self.db.upgrades, *step).await? {
        left.push(*step);
      }
    }
    Ok(left)
  }

  async fn run_claimed(&self, steps: &[Step]) -> anyhow::Result<()> {
    // Only now: another Core may have done them meanwhile.
    let left = self.steps_left(steps).await?;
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
      self.claim.hold().await?;
      let res = match step {
        Step::Backup => self.backup().await,
        Step::ServerRules => self.server_rules().await,
        Step::Jobs => self.jobs().await,
        Step::Alerters => self.alerters().await,
        Step::AlertAddresses => self.alert_addresses().await,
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

  /// Keeps the notes for the summary. Called before the changes they
  /// are about: a step which stops half way finds only the rest to
  /// change when it runs again. A note kept twice counts once.
  ///
  /// Fails when another Core took over, so every step has to call it
  /// between reading and changing, with or without notes.
  async fn keep_notes(
    &self,
    step: Step,
    notes: Vec<Document>,
  ) -> anyhow::Result<()> {
    self.claim.hold().await?;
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
    self.claim.hold().await?;
    let mut update = doc! { "$set": { "ts": tegu_timestamp() } };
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
    info!(
      "Backing up the database first. This can take minutes on a large database, don't stop Core meanwhile"
    );
    let unfinished = self.backups_folder.join(format!(
      "{UNFINISHED_BACKUP_NAME}{}",
      ObjectId::new().to_hex()
    ));
    let res = self.write_backup(&unfinished).await;
    if res.is_err() {
      // It may be large, and the next try starts over.
      let _ = tokio::fs::remove_dir_all(&unfinished).await;
      // Another Core removes the folder when it takes over: then that
      // is the reason to give.
      self.claim.hold().await?;
    }
    let folder = res?;
    let notes = vec![note(
      "The database as it was before is backed up in",
      folder.display().to_string(),
    )];
    self.record(Step::Backup, notes).await
  }

  /// Writes the backup to `unfinished`, and gives the folder it has
  /// once it is complete.
  async fn write_backup(
    &self,
    unfinished: &Path,
  ) -> anyhow::Result<PathBuf> {
    let advice = || {
      format!(
        "Core backs up the database before it upgrades it, and could not write the backup to {:?}. Nothing was changed. Make sure this folder ('backups_folder', TEGU_BACKUPS_FOLDER) exists, has space left and that Core can write to it, then start Core again",
        self.backups_folder
      )
    };
    // Not created here: a folder which isn't there is most likely a
    // volume which isn't mounted, and the backup would be lost with
    // the container.
    remove_unfinished_backups(self.backups_folder)
      .await
      .context("The backups folder can't be opened")
      .with_context(advice)?;
    let backup = utils::backup_to(
      &self.db.db,
      unfinished,
      // A copy of its own: each nightly backup overwrites the one
      // they share.
      &unfinished.join("Stats.gz"),
    )
    .await
    .with_context(advice)?;
    if !backup.skipped.is_empty() {
      return Err(anyhow!(
        "Core backs up the database before it upgrades it, and some documents can't be backed up. Nothing was changed. Repair or delete them in the database, then start Core again\n{}",
        backup.skipped.join("\n")
      ));
    }
    self.claim.hold().await?;
    finish_backup(self.backups_folder, unfinished)
      .await
      .with_context(advice)
  }

  /// Gives every server its rule for disk alerts, from the settings
  /// 2.4 had. One which has a rule keeps it. A template gets one too:
  /// brought back as a server, it still has its limits.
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
      // The summary says something else about a template.
      if !is_template(server) {
        notes.push(disk_rule_note(name, &rule, old));
      }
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
      let (set, titles) = alerter_changes(config);
      if set.is_empty() {
        continue;
      }
      let name = alerter.get_str("name").unwrap_or_default();
      notes.extend(titles.into_iter().map(|title| note(title, name)));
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

  /// Fills in the Variables and secrets the addresses of the alert
  /// destinations refer to, as 2.4 did at each alert: Tegu no longer
  /// has either. An address with one which isn't there stays as it is,
  /// for the admin to see what it was meant to be.
  async fn alert_addresses(&self) -> anyhow::Result<()> {
    const URL: &str = "config.endpoint.params.url";
    let mut found = Vec::new();
    for alerter in
      self.find("Alerter", Document::new(), "name").await?
    {
      let name = alerter.get_str("name").unwrap_or_default();
      let (Ok(id), Some(stored)) =
        (alerter.get_object_id("_id"), endpoint_url(&alerter))
      else {
        continue;
      };
      match encryption::open(
        stored,
        ALERTER_ENDPOINT_URL,
        &id.to_hex(),
      ) {
        Ok(url) if has_references(&url) => {
          found.push((id, name.to_string(), stored.to_string(), url));
        }
        Ok(_) => {}
        // Was no use before either.
        Err(e) => warn!(
          "The address of the alert destination '{name}' can't be decrypted, set it again | {e:#}"
        ),
      }
    }
    let mut notes = Vec::new();
    let mut changes = Vec::new();
    if !found.is_empty() {
      let references = self.references().await?;
      for (id, name, stored, url) in found {
        let Some(url) = references.fill_in(&url) else {
          notes.push(note(UNKNOWN_REFERENCE, name));
          continue;
        };
        let url =
          encryption::seal(&url, ALERTER_ENDPOINT_URL, &id.to_hex())
            .with_context(|| {
              format!("Failed to encrypt the address of '{name}'")
            })?;
        notes.push(note(FILLED_IN, name));
        changes.push((id, stored, url));
      }
    }
    self.keep_notes(Step::AlertAddresses, notes).await?;
    for (id, stored, url) in changes {
      self
        .collection("Alerter")
        .update_one(
          doc! { "_id": id, URL: stored },
          doc! { "$set": { URL: url } },
        )
        .await
        .context("Failed to set the address of a destination")?;
    }
    self.record(Step::AlertAddresses, Vec::new()).await
  }

  /// What an address can refer to.
  async fn references(&self) -> anyhow::Result<References> {
    // It can fetch a config file over the network, and blocks.
    let secrets = tokio::task::spawn_blocking(self.config_secrets)
      .await
      .context("Reading the secrets of the config files panicked")?
      .context("Failed to read the secrets of the config files")?;
    let variables =
      self.find("Variable", Document::new(), "name").await?;
    Ok(References::new(&variables, secrets))
  }

  /// Resolves the open alerts nothing would resolve any more. Those
  /// about offline servers too, though Tegu still has that kind: a
  /// server which is still offline gets a new one, by the rules of now.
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
      .map(|kind| match kind {
        "ServerUnreachable" => note(
          "Open alerts about offline servers marked resolved. A server which is still offline gets a new one after 3 minutes",
          "",
        ),
        kind => note(
          "Open alerts marked resolved, as Tegu no longer checks for them",
          kind,
        ),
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
    self.claim.hold().await?;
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
      let ts = tegu_timestamp();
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
    for (collection, title) in
      [("Server", SERVER_TEMPLATES), ("Alerter", ALERTER_TEMPLATES)]
    {
      let templates = self
        .find(collection, doc! { "template": true }, "name")
        .await?;
      notes.extend(templates.iter().map(|template| {
        note(title, template.get_str("name").unwrap_or_default())
      }));
    }
    for collection in ["Procedure", "Action"] {
      let mut filter = doc! {
        "$or": [
          {
            "config.schedule": { "$exists": true, "$ne": "" },
            "config.schedule_enabled": { "$ne": false },
          },
          { "config.run_at_startup": true },
        ],
      };
      if collection == "Procedure" {
        filter.insert(
          "name",
          doc! { "$nin": [
            ROTATE_SERVER_KEYS.procedure,
            BACKUP_DATABASE.procedure,
          ] },
        );
      }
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
    // In this order, by title.
    for title in
      [CAN_LOG_IN, NEEDS_PASSWORD, LOSES_LOG_IN, MACHINE_USER]
    {
      for ((user, account), log_in) in
        users.iter().zip(&accounts).zip(&log_ins)
      {
        if account_title(account, *log_in) == Some(title) {
          let name = user.get_str("username").unwrap_or_default();
          notes.push(note(title, name));
        }
      }
    }
    Ok(notes)
  }
}

const FILLED_IN: &str = "Alert destinations whose address now holds the values of the Variables and secrets it referred to";
const UNKNOWN_REFERENCE: &str = "Alert destinations which can't be reached, as their address refers to a Variable or secret Tegu couldn't read: set their address again";
const SERVER_TEMPLATES: &str = "Server templates, which Tegu no longer shows or connects to (they are kept in the database, set 'template' to false there to get one back)";
const ALERTER_TEMPLATES: &str = "Alert destinations which were templates, and are now like every other";

/// Whether 2.4 had the resource marked as a template.
fn is_template(resource: &Document) -> bool {
  resource.get_bool("template").unwrap_or_default()
}

/// The address of an alert destination, as stored.
fn endpoint_url(alerter: &Document) -> Option<&str> {
  alerter
    .get_document("config")
    .and_then(|config| config.get_document("endpoint"))
    .and_then(|endpoint| endpoint.get_document("params"))
    .and_then(|params| params.get_str("url"))
    .ok()
}

const CAN_LOG_IN: &str = "Accounts which can log in";
const NEEDS_PASSWORD: &str = "Accounts which can log in once they have a password, set with 'core set-password <username>' (logins through GitHub, Google and OIDC are gone)";
const LOSES_LOG_IN: &str = "Accounts which can't log in any more (they are kept in the database)";
const MACHINE_USER: &str = "Service users, which can't be used any more (they are kept in the database)";

/// What the summary lists the account under. Not at all if it was
/// disabled: nothing changes for it.
fn account_title(
  account: &Account,
  log_in: LogIn,
) -> Option<&'static str> {
  match log_in {
    LogIn::Yes => Some(CAN_LOG_IN),
    LogIn::NeedsPassword => Some(NEEDS_PASSWORD),
    LogIn::No if !account.enabled => None,
    LogIn::No if account.machine => Some(MACHINE_USER),
    LogIn::No => Some(LOSES_LOG_IN),
  }
}

/// Removes what earlier tries left behind. Fails when the folder can't
/// be read.
async fn remove_unfinished_backups(
  backups_folder: &Path,
) -> anyhow::Result<()> {
  let mut entries = tokio::fs::read_dir(backups_folder).await?;
  while let Some(entry) = entries.next_entry().await? {
    let name = entry.file_name();
    if !name.to_string_lossy().starts_with(UNFINISHED_BACKUP_NAME) {
      continue;
    }
    // Only costs space.
    if let Err(e) = tokio::fs::remove_dir_all(entry.path()).await {
      warn!(
        "Failed to remove the unfinished backup {:?} | {e:#}",
        entry.path()
      );
    }
  }
  Ok(())
}

/// Gives the complete backup its name: the first one which is free. A
/// folder which has it already is kept. It may be older than the
/// database is now: 2.4 can have run again in between, on a restored
/// database.
async fn finish_backup(
  backups_folder: &Path,
  unfinished: &Path,
) -> anyhow::Result<PathBuf> {
  let mut number = 1;
  loop {
    let folder = backups_folder.join(match number {
      1 => String::from(BACKUP_NAME),
      number => format!("{BACKUP_NAME}-{number}"),
    });
    // Never replaces anything but an empty folder.
    match tokio::fs::rename(unfinished, &folder).await {
      Ok(()) => return Ok(folder),
      Err(e)
        if matches!(
          e.kind(),
          ErrorKind::DirectoryNotEmpty
            | ErrorKind::AlreadyExists
            | ErrorKind::NotADirectory
        ) =>
      {
        number += 1;
      }
      Err(e) => {
        return Err(e).with_context(|| {
          format!("Failed to name the finished backup {folder:?}")
        });
      }
    }
  }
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

/// The alert kinds of 2.4 which 3.0 still opens.
const STILL_ALERTED: [&str; 2] = ["ServerDisk", "ServerUnreachable"];

/// The fields to set on an Alerter with this config, and what the
/// summary says about it, if anything.
fn alerter_changes(
  config: &Document,
) -> (Document, Vec<&'static str>) {
  let mut set = Document::new();
  let list = |field: &str| {
    config
      .get_array(field)
      .map(Vec::as_slice)
      .unwrap_or_default()
  };
  let kinds = list("alert_types");
  let mut nothing_left = !kinds.is_empty()
    && !kinds
      .iter()
      .filter_map(Bson::as_str)
      .any(|kind| STILL_ALERTED.contains(&kind));
  let mut fewer_resources = false;
  let mut no_resources = false;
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
      no_resources = servers.is_empty();
    }
    set.insert(field, servers);
  }
  nothing_left |= no_resources;
  let enabled = config.get_bool("enabled").unwrap_or_default();
  let mut titles = Vec::new();
  if nothing_left && enabled {
    set.insert("enabled", false);
    titles.push(
      "Alert destinations switched off, as they were only for alerts or resources Tegu no longer has",
    );
  }
  if no_resources {
    titles.push(
      "Alert destinations which are off and have no server left to be limited to: once switched on, they are for every server",
    );
  } else if fewer_resources && !(nothing_left && enabled) {
    titles.push("Alert destinations now limited to their servers");
  }
  // The fields are those of the config.
  let set = set
    .into_iter()
    .map(|(field, value)| (format!("config.{field}"), value))
    .collect();
  (set, titles)
}

#[cfg(test)]
mod tests;
