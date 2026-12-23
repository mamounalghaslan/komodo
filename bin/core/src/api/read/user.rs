use anyhow::Context;
use database::mungos::{
  by_id::find_one_by_id,
  find::find_collect,
  mongodb::{bson::doc, options::FindOptions},
};
use komodo_client::{
  api::read::{
    GetUsername, GetUsernameResponse, ListLoginRecords,
    ListLoginRecordsResponse,
  },
  entities::user::admin_service_user,
};
use mogh_resolver::Resolve;

use crate::{
  helpers::{
    query::get_user,
    status::{NotFoundContext as _, request_object_id},
  },
  state::db_client,
};

use super::ReadArgs;

impl Resolve<ReadArgs> for GetUsername {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetUsernameResponse> {
    if let Some(user) = admin_service_user(&self.user_id) {
      return Ok(GetUsernameResponse {
        username: user.username,
      });
    }

    request_object_id(&self.user_id)?;
    let user = find_one_by_id(&db_client().users, &self.user_id)
      .await
      .context("failed at mongo query for user")?
      .not_found_context("no user found with id")?;

    Ok(GetUsernameResponse {
      username: user.username,
    })
  }
}

const LOGIN_RECORDS_PAGE_SIZE: i64 = 100;

impl Resolve<ReadArgs> for ListLoginRecords {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListLoginRecordsResponse> {
    let mut filter = doc! {};
    if let Some(user) = &self.user {
      filter.insert("user_id", get_user(user).await?.id);
    }
    let mut records = find_collect(
      &db_client().login_records,
      filter,
      FindOptions::builder()
        .sort(doc! { "ts": -1 })
        .skip(self.page as u64 * LOGIN_RECORDS_PAGE_SIZE as u64)
        // One more, to know whether there is a next page.
        .limit(LOGIN_RECORDS_PAGE_SIZE + 1)
        .build(),
    )
    .await
    .context("Failed to query database for login records")?;
    let next_page = if records.len() as i64 > LOGIN_RECORDS_PAGE_SIZE
    {
      records.truncate(LOGIN_RECORDS_PAGE_SIZE as usize);
      Some(self.page + 1)
    } else {
      None
    };
    Ok(ListLoginRecordsResponse { records, next_page })
  }
}
