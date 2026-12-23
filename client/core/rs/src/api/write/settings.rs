use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{
  api::write::KomodoWriteRequest,
  entities::monitor_settings::{JobKind, MonitorSettings},
};

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/UpdateDiskLimits",
  description = "**Admin only.** Set the disk limits of every server without a rule of its own.",
  request_body(content = UpdateDiskLimits),
  responses(
    (status = 200, description = "The monitor settings", body = MonitorSettings),
    (status = 400, description = "Limits which can't be used", body = mogh_error::Serror),
  ),
)]
pub fn update_disk_limits() {}

/// **Admin only.** Set the disk limits of every server without a rule
/// of its own. They apply from the next poll of the servers, also to
/// the open alerts.
/// Response: [MonitorSettings]
#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoWriteRequest)]
#[response(MonitorSettings)]
#[error(mogh_error::Error)]
pub struct UpdateDiskLimits {
  /// Usage percentage which opens a WARNING alert: above 0, and below
  /// `critical`.
  pub warning: f64,
  /// Usage percentage which makes it CRITICAL: at most 100.
  pub critical: f64,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/UpdateJob",
  description = "**Admin only.** Turn a daily job on or off, and set its time of day.",
  request_body(content = UpdateJob),
  responses(
    (status = 200, description = "The monitor settings", body = MonitorSettings),
    (status = 400, description = "A time which can't be used", body = mogh_error::Serror),
  ),
)]
pub fn update_job() {}

/// **Admin only.** Turn a daily job on or off, and set its time of
/// day. No restart is needed, and a run in progress is not stopped.
/// Response: [MonitorSettings]
#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoWriteRequest)]
#[response(MonitorSettings)]
#[error(mogh_error::Error)]
pub struct UpdateJob {
  pub job: JobKind,
  pub enabled: bool,
  /// `HH:MM` (24 h), in the time zone of Komodo Core.
  pub time: String,
}
