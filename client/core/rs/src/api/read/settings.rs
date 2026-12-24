use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::monitor_settings::{
  JobListItem, MonitorSettings,
};

use super::TeguReadRequest;

//

/// Get the disk limits every server follows, and the settings of the
/// daily jobs. The defaults while nothing was changed.
/// Response: [GetMonitorSettingsResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[empty_traits(TeguReadRequest)]
#[response(GetMonitorSettingsResponse)]
#[error(mogh_error::Error)]
pub struct GetMonitorSettings {}

#[typeshare]
pub type GetMonitorSettingsResponse = MonitorSettings;

//

/// List the fixed daily jobs, with their last and next run.
/// Response: [ListJobsResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[empty_traits(TeguReadRequest)]
#[response(ListJobsResponse)]
#[error(mogh_error::Error)]
pub struct ListJobs {}

#[typeshare]
pub type ListJobsResponse = Vec<JobListItem>;
