use komodo_client::{
  api::read::*,
  entities::alerter::{Alerter, AlerterListItem, AlerterSortBy},
};
use mogh_resolver::Resolve;

use crate::{resource, state::all_resources_cache};

use super::{ReadArgs, list_limit};

impl Resolve<ReadArgs> for GetAlerter {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<Alerter> {
    let mut alerter = resource::get::<Alerter>(&self.alerter).await?;
    resource::secrets::open_or_redact::<Alerter>(&mut alerter);
    Ok(alerter)
  }
}

impl Resolve<ReadArgs> for ListAlerters {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<Vec<AlerterListItem>> {
    let limit = list_limit(self.limit);
    let sort_by: resource::ListItemSort<AlerterListItem> =
      match self.sort_by {
        AlerterSortBy::Name => resource::ListItemSort::Name,
        AlerterSortBy::Type => {
          resource::ListItemSort::DbField("config.endpoint.type")
        }
        AlerterSortBy::Enabled => {
          resource::ListItemSort::DbField("config.enabled")
        }
      };
    Ok(
      resource::list_items::<Alerter>(
        self.query,
        resource::ListItemsQueryOptions {
          limit,
          page: self.page,
          sort_desc: self.sort_desc,
          sort_by,
        },
        |_| true,
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListFullAlerters {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListFullAlertersResponse> {
    let limit = list_limit(self.limit);
    let mut resources = resource::list_full::<Alerter>(
      self.query,
      limit as i64,
      self.page.saturating_mul(limit),
    )
    .await?;
    resource::secrets::open_or_redact_list::<Alerter>(&mut resources);
    Ok(resources)
  }
}

impl Resolve<ReadArgs> for GetAlertersSummary {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetAlertersSummaryResponse> {
    let total = all_resources_cache().load().alerters.len();
    let res = GetAlertersSummaryResponse {
      total: total as u32,
    };
    Ok(res)
  }
}
