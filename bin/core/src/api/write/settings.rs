use anyhow::{Context, anyhow};
use database::{
  MONITOR_SETTINGS_ID,
  mungos::mongodb::bson::{doc, to_bson},
};
use komodo_client::{
  api::write::{UpdateAlertSwitch, UpdateDiskLimits, UpdateJob},
  entities::{
    Operation, ResourceTarget,
    monitor_settings::{
      AlertSwitch, DiskLimits, JobKind, JobSettings, MonitorSettings,
    },
    user::User,
  },
};
use mogh_error::AddStatusCodeError;
use mogh_resolver::Resolve;
use reqwest::StatusCode;

use crate::{
  helpers::{
    query::get_monitor_settings,
    update::{add_update, make_update},
  },
  jobs,
  state::db_client,
};

use super::WriteArgs;

impl Resolve<WriteArgs> for UpdateDiskLimits {
  #[instrument(
    "UpdateDiskLimits",
    skip_all,
    fields(
      operator = user.id,
      warning = self.warning,
      critical = self.critical,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<MonitorSettings> {
    let UpdateDiskLimits { warning, critical } = self;
    let limits = DiskLimits { warning, critical };
    limits
      .validate()
      .map_err(|e| anyhow!(e).status_code(StatusCode::BAD_REQUEST))?;

    let previous = get_monitor_settings().await?;
    if previous.disk == limits {
      return Ok(previous);
    }

    // Only this field: the rest of the document may be missing, or
    // changed by another request meanwhile.
    db_client()
      .settings
      .update_one(
        doc! { "_id": MONITOR_SETTINGS_ID },
        doc! { "$set": {
          "disk": to_bson(&limits)
            .context("Failed to serialize the disk limits")?
        } },
      )
      .upsert(true)
      .await
      .context("Failed to update the disk limits on db")?;

    record_change(
      user,
      "Update disk limits",
      format!(
        "Warning: {} % -> {warning} %\nCritical: {} % -> {critical} %",
        previous.disk.warning, previous.disk.critical,
      ),
    )
    .await?;

    Ok(get_monitor_settings().await?)
  }
}

impl Resolve<WriteArgs> for UpdateAlertSwitch {
  #[instrument(
    "UpdateAlertSwitch",
    skip_all,
    fields(
      operator = user.id,
      alert = ?self.alert,
      enabled = self.enabled,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<MonitorSettings> {
    let UpdateAlertSwitch { alert, enabled } = self;
    let previous = get_monitor_settings().await?;
    let (field, name, before) = match alert {
      AlertSwitch::ServerOffline => (
        "alert_server_offline",
        "Server offline",
        previous.alert_server_offline,
      ),
      AlertSwitch::JobFailed => (
        "alert_job_failed",
        "Backup or key rotation failed",
        previous.alert_job_failed,
      ),
    };
    if before == enabled {
      return Ok(previous);
    }

    // Only this field, as above.
    db_client()
      .settings
      .update_one(
        doc! { "_id": MONITOR_SETTINGS_ID },
        doc! { "$set": { field: enabled } },
      )
      .upsert(true)
      .await
      .context("Failed to update the alert on db")?;

    let describe = |on| if on { "on" } else { "off" };
    record_change(
      user,
      "Update alert",
      format!(
        "{name}: {} -> {}",
        describe(before),
        describe(enabled)
      ),
    )
    .await?;

    Ok(get_monitor_settings().await?)
  }
}

impl Resolve<WriteArgs> for UpdateJob {
  #[instrument(
    "UpdateJob",
    skip_all,
    fields(
      operator = user.id,
      job = ?self.job,
      enabled = self.enabled,
      time = self.time,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<MonitorSettings> {
    let UpdateJob { job, enabled, time } = self;
    jobs::parse_time(&time)
      .map_err(|e| e.status_code(StatusCode::BAD_REQUEST))?;
    let settings = JobSettings { enabled, time };

    let previous = get_monitor_settings().await?;
    let (field, name, before) = match job {
      JobKind::RotateServerKeys => (
        "rotate_server_keys",
        "Rotate server keys",
        &previous.rotate_server_keys,
      ),
      JobKind::BackupDatabase => (
        "backup_database",
        "Back up the database",
        &previous.backup_database,
      ),
    };
    if before == &settings {
      return Ok(previous);
    }

    // Only this job's field, so the disk limits and the other job
    // are kept.
    db_client()
      .settings
      .update_one(
        doc! { "_id": MONITOR_SETTINGS_ID },
        doc! { "$set": {
          field: to_bson(&settings)
            .context("Failed to serialize the job settings")?
        } },
      )
      .upsert(true)
      .await
      .context("Failed to update the job on db")?;

    let describe = |job: &JobSettings| {
      let on = if job.enabled { "on" } else { "off" };
      format!("{on}, at {}", job.time)
    };
    record_change(
      user,
      "Update job",
      format!(
        "{name}: {} -> {}",
        describe(before),
        describe(&settings)
      ),
    )
    .await?;

    Ok(get_monitor_settings().await?)
  }
}

/// Records a change of the settings as an Update.
async fn record_change(
  user: &User,
  stage: &str,
  change: String,
) -> anyhow::Result<()> {
  let mut update = make_update(
    ResourceTarget::system(),
    Operation::UpdateMonitorSettings,
    user,
  );
  update.push_simple_log(stage, change);
  update.finalize();
  add_update(update).await?;
  Ok(())
}
