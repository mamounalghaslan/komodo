use komodo_client::api::read::{
  GetMonitorSettings, GetMonitorSettingsResponse,
};
use mogh_resolver::Resolve;

use crate::helpers::query::get_monitor_settings;

use super::ReadArgs;

impl Resolve<ReadArgs> for GetMonitorSettings {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetMonitorSettingsResponse> {
    Ok(get_monitor_settings().await?)
  }
}
