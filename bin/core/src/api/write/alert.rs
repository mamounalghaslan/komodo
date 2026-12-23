use anyhow::Context;
use database::mungos::mongodb::bson::doc;
use komodo_client::{
  api::write::CloseAlert,
  entities::{NoData, komodo_timestamp},
};
use mogh_resolver::Resolve;

use crate::{
  api::write::WriteArgs,
  helpers::status::{not_found, request_object_id},
  state::db_client,
};

impl Resolve<WriteArgs> for CloseAlert {
  #[instrument(
    "CloseAlert",
    skip_all,
    fields(
      operator = user.id,
      alert_id = self.id,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> Result<Self::Response, Self::Error> {
    let res = db_client()
      .alerts
      .update_one(
        doc! { "_id": request_object_id(&self.id)? },
        doc! { "$set": {
          "resolved": true,
          "resolved_ts": komodo_timestamp()
        } },
      )
      .await
      .context("Failed to close Alert on database")?;
    if res.matched_count == 0 {
      return Err(not_found("No Alert found with given id").into());
    }
    Ok(NoData {})
  }
}
