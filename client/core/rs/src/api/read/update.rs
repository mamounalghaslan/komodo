use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::{
  MongoDocument,
  update::{Update, UpdateListItem},
};

use super::KomodoReadRequest;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/GetUpdate",
  description = "Get all data for the target update. The tomls and log texts need Write on the target (hidden otherwise).",
  request_body(content = GetUpdate),
  responses(
    (status = 200, description = "The update", body = GetUpdateResponse),
  ),
)]
pub fn get_update() {}

/// Get all data for the target update.
/// Response: [Update].
///
/// The texts (`prev_toml`, `current_toml`, and each log's `command`,
/// `stdout` and `stderr`) can quote secrets, so they are only for
/// admins and users with Write on the Update's target. For others
/// they read "Hidden: needs Write.".
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(GetUpdateResponse)]
#[error(mogh_error::Error)]
pub struct GetUpdate {
  /// The update id.
  pub id: String,
}

#[typeshare]
pub type GetUpdateResponse = Update;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/ListUpdates",
  description = "Paginated endpoint for updates matching optional query.",
  request_body(content = ListUpdates),
  responses(
    (status = 200, description = "The paginated list of updates", body = ListUpdatesResponse),
  ),
)]
pub fn list_updates() {}

/// Paginated endpoint for updates matching optional query.
/// More recent updates will be returned first.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(ListUpdatesResponse)]
#[error(mogh_error::Error)]
pub struct ListUpdates {
  /// An optional mongo query to filter the updates.
  /// The texts of an update (its tomls, and each log's command and
  /// output) are stored encrypted, so no query matches on them, an
  /// admin's included: filter on eg. `operation`, `target`, `status`,
  /// `logs.stage` or `logs.success`, then read the texts of the
  /// updates found with [GetUpdate].
  /// For non admins it may only match on values (eg. `$and`, `$or`, `$in`,
  /// `$regex`, `$elemMatch`): operators evaluating expressions
  /// (`$expr`, `$where`, `$function`...) are refused with `400`. Nor
  /// may it name the texts, which [GetUpdate] hides from users without
  /// Write (`prev_toml`, `current_toml`, `sealed` where they are
  /// stored encrypted, the `logs` as a whole, a log's `command`,
  /// `stdout` or `stderr`): the logs can be matched on `logs.stage`,
  /// `logs.success`, `logs.start_ts` and `logs.end_ts` (also inside
  /// `$elemMatch`).
  #[cfg_attr(feature = "utoipa", schema(value_type = Option<serde_json::Value>))]
  pub query: Option<MongoDocument>,
  /// Page of updates. Default is 0, which is the most recent data.
  /// Use with the `next_page` field of the response.
  #[serde(default)]
  pub page: u32,
}

/// Response for [ListUpdates].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ListUpdatesResponse {
  /// The page of updates, sorted by timestamp descending.
  pub updates: Vec<UpdateListItem>,
  /// If there is a next page of data, pass this to `page` to get it.
  pub next_page: Option<u32>,
}
