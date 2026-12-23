use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::monitor_settings::{
  JobListItem, MonitorSettings,
};

use super::KomodoReadRequest;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/GetMonitorSettings",
  description = "Get the disk limits every server follows, and the settings of the daily jobs.",
  request_body(content = GetMonitorSettings),
  responses(
    (status = 200, description = "The monitor settings", body = GetMonitorSettingsResponse),
  ),
)]
pub fn get_monitor_settings() {}

/// Get the disk limits every server follows, and the settings of the
/// daily jobs. The defaults while nothing was changed.
/// Response: [GetMonitorSettingsResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(GetMonitorSettingsResponse)]
#[error(mogh_error::Error)]
pub struct GetMonitorSettings {}

#[typeshare]
pub type GetMonitorSettingsResponse = MonitorSettings;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/ListJobs",
  description = "List the fixed daily jobs, with their last and next run.",
  request_body(content = ListJobs),
  responses(
    (status = 200, description = "The jobs", body = ListJobsResponse),
  ),
)]
pub fn list_jobs() {}

/// List the fixed daily jobs, with their last and next run.
/// Response: [ListJobsResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(ListJobsResponse)]
#[error(mogh_error::Error)]
pub struct ListJobs {}

#[typeshare]
pub type ListJobsResponse = Vec<JobListItem>;
