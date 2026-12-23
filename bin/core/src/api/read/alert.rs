use anyhow::Context;
use database::mungos::{
  by_id::find_one_by_id,
  find::find_collect,
  mongodb::{bson::doc, options::FindOptions},
};
use komodo_client::api::read::{
  GetAlert, GetAlertResponse, ListAlerts, ListAlertsResponse,
};
use mogh_resolver::Resolve;

use crate::{
  helpers::status::{NotFoundContext as _, request_object_id},
  state::db_client,
};

use super::ReadArgs;

const NUM_ALERTS_PER_PAGE: u64 = 100;

impl Resolve<ReadArgs> for ListAlerts {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListAlertsResponse> {
    let alerts = find_collect(
      &db_client().alerts,
      self.query,
      FindOptions::builder()
        .sort(doc! { "ts": -1 })
        .limit(NUM_ALERTS_PER_PAGE as i64)
        .skip(self.page.saturating_mul(NUM_ALERTS_PER_PAGE))
        .build(),
    )
    .await
    .context("failed to get alerts from db")?;

    let next_page = if alerts.len() < NUM_ALERTS_PER_PAGE as usize {
      None
    } else {
      Some((self.page + 1) as i64)
    };

    let res = ListAlertsResponse { next_page, alerts };

    Ok(res)
  }
}

impl Resolve<ReadArgs> for GetAlert {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetAlertResponse> {
    request_object_id(&self.id)?;
    let alert = find_one_by_id(&db_client().alerts, &self.id)
      .await
      .context("failed to query db for alert")?
      .not_found_context("no alert found with given id")?;
    Ok(alert)
  }
}
