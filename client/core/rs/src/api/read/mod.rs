use mogh_resolver::{HasResponse, Resolve};
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

#[cfg(feature = "utoipa")]
pub mod openapi;

mod alert;
mod alerter;
mod disk;
mod docker;
mod server;
mod settings;
mod update;
mod user;

pub use alert::*;
pub use alerter::*;
pub use disk::*;
pub use docker::*;
pub use server::*;
pub use settings::*;
pub use update::*;
pub use user::*;

use crate::entities::{Timelength, U64};

pub trait KomodoReadRequest: HasResponse {}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/GetVersion",
  description = "Get the version of the Komodo Core API.",
  request_body(content = GetVersion),
  responses(
    (status = 200, description = "Komodo Core version", body = GetVersionResponse),
  ),
)]
pub fn get_version() {}

/// Get the version of the Komodo Core API.
/// Response: [GetVersionResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(GetVersionResponse)]
#[error(mogh_error::Error)]
pub struct GetVersion {}

/// Response for [GetVersion].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct GetVersionResponse {
  /// The version of the Komodo Core API.
  pub version: String,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/GetCoreInfo",
  description = "Get information about the Komodo Core API configuration.",
  request_body(content = GetCoreInfo),
  responses(
    (status = 200, description = "Komodo Core info", body = GetCoreInfoResponse),
  ),
)]
pub fn get_core_info() {}

/// Get information about the Komodo Core API configuration.
/// Response: [GetCoreInfoResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(GetCoreInfoResponse)]
#[error(mogh_error::Error)]
pub struct GetCoreInfo {}

/// Response for [GetCoreInfo].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct GetCoreInfoResponse {
  /// The title assigned to this core api.
  pub title: String,
  /// The monitoring interval of this core api.
  pub monitoring_interval: Timelength,
  /// Whether UI write access should be disabled
  pub ui_write_disabled: bool,
  /// Whether confirm dialog should be disabled
  pub disable_confirm_dialog: bool,
  /// Whether to disable websocket automatic reconnect.
  pub disable_websocket_reconnect: bool,
  /// TZ identifier Core is using, if manually set.
  pub timezone: String,
  /// Public key for Core / Periphery authentication, followed by a
  /// `.` and the fingerprint of Core's post-quantum (ML-DSA-65) key
  /// when its private key has one: `<public key>.<fingerprint>`. A
  /// Periphery pinning this form requires both from Core's first
  /// login. For a Periphery before v2.4, give it the part before
  /// the `.`.
  pub public_key: String,
  /// Default pagination limit for the UI to use.
  pub default_pagination_limit: U64,
}
