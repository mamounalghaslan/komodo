use std::collections::VecDeque;

use anyhow::{Context, anyhow};
use database::{
  bson::to_bson,
  end_sessions_set,
  mungos::{by_id::update_one_by_id, mongodb::bson::doc},
};
use komodo_client::{
  api::write::*,
  entities::{NoData, ResourceTargetVariant, komodo_timestamp},
};
use mogh_error::AddStatusCodeError;
use mogh_resolver::Resolve;
use reqwest::StatusCode;

use crate::{helpers::query::get_user, state::db_client};

use super::WriteArgs;

//

const RECENTLY_VIEWED_MAX: usize = 10;

impl Resolve<WriteArgs> for PushRecentlyViewed {
  #[instrument(
    "PushRecentlyViewed",
    level = "debug",
    skip_all,
    fields(
      user_id = user.id,
      resource = format!("{:?}", self.resource)
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<PushRecentlyViewedResponse> {
    let user = get_user(&user.id).await?;

    let (resource_type, id) = self.resource.extract_variant_id();
    if resource_type == ResourceTargetVariant::Removed {
      return Err(
        anyhow!(
          "Unknown resource type: {}",
          self.resource.type_name()
        )
        .status_code(StatusCode::BAD_REQUEST),
      );
    }

    let field = format!("recents.{resource_type}");

    let update = match user.recents.get(&resource_type) {
      Some(recents) => {
        let mut recents = recents
          .iter()
          .filter(|_id| !id.eq(*_id))
          .take(RECENTLY_VIEWED_MAX - 1)
          .collect::<VecDeque<_>>();

        recents.push_front(id);

        doc! { &field: to_bson(&recents)? }
      }
      None => {
        doc! { &field: [id] }
      }
    };

    update_one_by_id(
      &db_client().users,
      &user.id,
      database::mungos::update::Update::Set(update),
      None,
    )
    .await
    .with_context(|| format!("Failed to update user '{field}'"))?;

    Ok(PushRecentlyViewedResponse {})
  }
}

//

impl Resolve<WriteArgs> for SetLastSeenUpdate {
  #[instrument(
    "SetLastSeenUpdate",
    level = "debug",
    skip_all,
    fields(user_id = user.id)
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<SetLastSeenUpdateResponse> {
    update_one_by_id(
      &db_client().users,
      &user.id,
      database::mungos::update::Update::Set(doc! {
        "last_update_view": komodo_timestamp()
      }),
      None,
    )
    .await
    .context("Failed to update user 'last_update_view'")?;

    Ok(SetLastSeenUpdateResponse {})
  }
}

//

impl Resolve<WriteArgs> for EndUserSessions {
  #[instrument(
    "EndUserSessions",
    skip_all,
    fields(operator = user.id)
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<EndUserSessionsResponse> {
    update_one_by_id(
      &db_client().users,
      &user.id,
      doc! { "$set": end_sessions_set(None) },
      None,
    )
    .await
    .context("Failed to end user sessions on database")?;
    Ok(NoData {})
  }
}
