use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::update::Update;

use super::KomodoExecuteRequest;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/TestAlerter",
  description = "Tests an Alerter's ability to reach the configured endpoint.",
  request_body(content = TestAlerter),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn test_alerter() {}

/// Tests an Alerters ability to reach the configured endpoint. Response: [Update]
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct TestAlerter {
  /// Name or id
  pub alerter: String,
}
