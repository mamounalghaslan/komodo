use jiff::Timestamp;
use komodo_client::api::read::{
  GetMonitorSettings, GetMonitorSettingsResponse, ListJobs,
  ListJobsResponse,
};
use mogh_resolver::Resolve;

use crate::{helpers::query::get_monitor_settings, jobs};

use super::ReadArgs;

impl Resolve<ReadArgs> for GetMonitorSettings {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetMonitorSettingsResponse> {
    Ok(get_monitor_settings().await?)
  }
}

impl Resolve<ReadArgs> for ListJobs {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListJobsResponse> {
    Ok(jobs::list_jobs(Timestamp::now()).await?)
  }
}
