use anyhow::{Context, anyhow};
use database::{
  MONITOR_SETTINGS_ID,
  mungos::mongodb::bson::{doc, to_bson},
};
use komodo_client::{
  api::write::UpdateDiskLimits,
  entities::{
    Operation, ResourceTarget,
    monitor_settings::{DiskLimits, MonitorSettings},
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
    WriteArgs { user, .. }: &WriteArgs,
  ) -> mogh_error::Result<MonitorSettings> {
    if !user.admin {
      return Err(
        anyhow!("This call is admin only")
          .status_code(StatusCode::FORBIDDEN),
      );
    }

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
