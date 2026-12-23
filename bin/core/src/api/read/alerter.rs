use komodo_client::{
  api::read::*,
  entities::alerter::{Alerter, AlerterListItem, AlerterSortBy},
};
use mogh_resolver::Resolve;

use crate::resource;

use super::{ReadArgs, list_limit};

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
