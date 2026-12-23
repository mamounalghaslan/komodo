use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::login_record::LoginRecord;

use super::KomodoReadRequest;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/ListLoginRecords",
  description = "List login records, most recent first.",
  request_body(content = ListLoginRecords),
  responses(
    (status = 200, description = "The page of login records", body = ListLoginRecordsResponse),
  ),
)]
pub fn list_login_records() {}

/// List login records, most recent first, 100 per page.
/// Response: [ListLoginRecordsResponse]
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Default, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(ListLoginRecordsResponse)]
#[error(mogh_error::Error)]
pub struct ListLoginRecords {
  /// Filter by user id or username.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub user: Option<String>,
  /// The page of records, starting at 0.
  #[serde(default)]
  pub page: u32,
}

/// Response for [ListLoginRecords].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ListLoginRecordsResponse {
  pub records: Vec<LoginRecord>,
  /// The next page, if there are more records.
  pub next_page: Option<u32>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/GetUsername",
  description = "Gets the username of a specific user.",
  request_body(content = GetUsername),
  responses(
    (status = 200, description = "The username response", body = GetUsernameResponse),
  ),
)]
pub fn get_username() {}

/// Gets the username of a specific user.
/// Response: [GetUsernameResponse]
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(GetUsernameResponse)]
#[error(mogh_error::Error)]
pub struct GetUsername {
  /// The id of the user.
  pub user_id: String,
}

/// Response for [GetUsername].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct GetUsernameResponse {
  /// The username of the user.
  pub username: String,
}
