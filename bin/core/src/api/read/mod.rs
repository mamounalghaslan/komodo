use axum::{Extension, Router, extract::Path, routing::post};
use komodo_client::{api::read::*, entities::user::User};
use mogh_error::Response;
use mogh_error::{Json, Variant};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumDiscriminants};
use typeshare::typeshare;
use uuid::Uuid;

use crate::{
  auth::authenticated,
  config::{core_config, core_public_key},
  helpers::status::marked_status,
};

mod alert;
mod alerter;
mod disk;
mod docker;
mod onboarding_key;
mod permission;
mod server;
mod settings;
mod tag;
mod terminal;
mod update;
mod user;
mod user_group;
mod variable;

pub struct ReadArgs {
  pub user: User,
}

/// Resolve the page limit for List apis, falling back to the
/// configured `default_pagination_limit` when not provided.
fn list_limit(limit: Option<u64>) -> u64 {
  limit.unwrap_or(core_config().default_pagination_limit)
}

#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, Resolve, EnumDiscriminants,
)]
#[strum_discriminants(
  name(ReadRequestMethod),
  derive(Display, Deserialize)
)]
#[args(ReadArgs)]
#[response(Response)]
#[error(mogh_error::Error)]
#[serde(tag = "type", content = "params")]
enum ReadRequest {
  GetVersion(GetVersion),
  GetCoreInfo(GetCoreInfo),
  ListSecrets(ListSecrets),

  // ==== SERVER ====
  GetServersSummary(GetServersSummary),
  GetServer(GetServer),
  GetServerState(GetServerState),
  GetPeripheryInformation(GetPeripheryInformation),
  GetServerActionState(GetServerActionState),
  ListServers(ListServers),
  ListFullServers(ListFullServers),

  // ==== TERMINAL ====
  ListTerminals(ListTerminals),

  // ==== CONTAINER ====
  #[serde(alias = "GetDockerContainersSummary")]
  #[strum_discriminants(serde(alias = "GetDockerContainersSummary"))]
  GetContainersSummary(GetContainersSummary),
  #[serde(alias = "ListAllDockerContainers")]
  #[strum_discriminants(serde(alias = "ListAllDockerContainers"))]
  ListAllContainers(ListAllContainers),
  #[serde(alias = "ListDockerContainers")]
  #[strum_discriminants(serde(alias = "ListDockerContainers"))]
  ListContainers(ListContainers),
  #[serde(alias = "InspectDockerContainer")]
  #[strum_discriminants(serde(alias = "InspectDockerContainer"))]
  InspectContainer(InspectContainer),
  GetContainerLog(GetContainerLog),
  SearchContainerLog(SearchContainerLog),
  ListComposeProjects(ListComposeProjects),
  #[serde(alias = "ListDockerNetworks")]
  #[strum_discriminants(serde(alias = "ListDockerNetworks"))]
  ListNetworks(ListNetworks),
  #[serde(alias = "InspectDockerNetwork")]
  #[strum_discriminants(serde(alias = "InspectDockerNetwork"))]
  InspectNetwork(InspectNetwork),
  #[serde(alias = "ListDockerImages")]
  #[strum_discriminants(serde(alias = "ListDockerImages"))]
  ListImages(ListImages),
  ListAllImages(ListAllImages),
  #[serde(alias = "InspectDockerImage")]
  #[strum_discriminants(serde(alias = "InspectDockerImage"))]
  InspectImage(InspectImage),
  #[serde(alias = "ListDockerImageHistory")]
  #[strum_discriminants(serde(alias = "ListDockerImageHistory"))]
  ListImageHistory(ListImageHistory),
  #[serde(alias = "ListDockerVolumes")]
  #[strum_discriminants(serde(alias = "ListDockerVolumes"))]
  ListVolumes(ListVolumes),
  ListAllVolumes(ListAllVolumes),
  #[serde(alias = "InspectDockerVolume")]
  #[strum_discriminants(serde(alias = "InspectDockerVolume"))]
  InspectVolume(InspectVolume),

  // ==== SERVER STATS ====
  GetSystemInformation(GetSystemInformation),
  GetSystemStats(GetSystemStats),
  GetHistoricalServerStats(GetHistoricalServerStats),
  ListSystemProcesses(ListSystemProcesses),

  // ==== ALERTER ====
  GetAlertersSummary(GetAlertersSummary),
  GetAlerter(GetAlerter),
  ListAlerters(ListAlerters),
  ListFullAlerters(ListFullAlerters),

  // ==== TAG ====
  GetTag(GetTag),
  ListTags(ListTags),

  // ==== USER ====
  GetUsername(GetUsername),
  GetPermission(GetPermission),
  FindUser(FindUser),
  ListUsers(ListUsers),
  ListApiKeys(ListApiKeys),
  ListApiKeysForServiceUser(ListApiKeysForServiceUser),
  ListSigningKeys(ListSigningKeys),
  ListSigningKeysForServiceUser(ListSigningKeysForServiceUser),
  ListLoginRecords(ListLoginRecords),
  ListPermissions(ListPermissions),
  ListUserTargetPermissions(ListUserTargetPermissions),

  // ==== USER GROUP ====
  GetUserGroup(GetUserGroup),
  ListUserGroups(ListUserGroups),

  // ==== UPDATE ====
  GetUpdate(GetUpdate),
  ListUpdates(ListUpdates),

  // ==== ALERT ====
  ListAlerts(ListAlerts),
  GetAlert(GetAlert),

  // ==== DISK ====
  ListLatestDiskScans(ListLatestDiskScans),
  ListDiskScanSummaries(ListDiskScanSummaries),
  ListDiskScanHistory(ListDiskScanHistory),

  // ==== SETTINGS ====
  GetMonitorSettings(GetMonitorSettings),
  ListJobs(ListJobs),

  // ==== VARIABLE ====
  GetVariable(GetVariable),
  ListVariables(ListVariables),

  // ==== ONBOARDING KEY ====
  ListOnboardingKeys(ListOnboardingKeys),
}

pub fn router() -> Router {
  authenticated::<true>(
    Router::new()
      .route("/", post(handler))
      .route("/{variant}", post(variant_handler)),
  )
}

async fn variant_handler(
  user: Extension<User>,
  Path(Variant { variant }): Path<Variant>,
  Json(params): Json<serde_json::Value>,
) -> mogh_error::Result<axum::response::Response> {
  // An unknown method (or alias of one) or params which don't
  // parse: 422, naming the field, never a value of the params.
  let req: ReadRequest =
    mogh_error::variant_request(&variant, params)?;
  handler(user, Json(req)).await
}

async fn handler(
  Extension(user): Extension<User>,
  Json(request): Json<ReadRequest>,
) -> mogh_error::Result<axum::response::Response> {
  let req_id = Uuid::new_v4();
  let method: ReadRequestMethod = (&request).into();

  let user_id = user.id.clone();
  let username = user.username.clone();

  trace!(
    req_id = req_id.to_string(),
    method = method.to_string(),
    user_id,
    username,
    "READ REQUEST",
  );

  let res = request.resolve(&ReadArgs { user }).await;

  if let Err(e) = &res {
    trace!(
      req_id = req_id.to_string(),
      method = method.to_string(),
      user_id,
      username,
      "READ REQUEST | ERROR: {:#}",
      e.error
    );
  }

  res.map(|res| res.0).map_err(marked_status)
}

impl Resolve<ReadArgs> for GetVersion {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetVersionResponse> {
    Ok(GetVersionResponse {
      version: env!("CARGO_PKG_VERSION").to_string(),
    })
  }
}

//

impl Resolve<ReadArgs> for GetCoreInfo {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<GetCoreInfoResponse> {
    let config = core_config();
    let info = GetCoreInfoResponse {
      title: config.title.clone(),
      monitoring_interval: config.monitoring_interval,
      transparent_mode: config.transparent_mode,
      ui_write_disabled: config.ui_write_disabled,
      disable_confirm_dialog: config.disable_confirm_dialog,
      disable_non_admin_create: config.disable_non_admin_create,
      disable_websocket_reconnect: config.disable_websocket_reconnect,
      timezone: config.timezone.clone(),
      default_pagination_limit: config.default_pagination_limit,
      public_key: core_public_key(),
    };
    Ok(info)
  }
}

//

impl Resolve<ReadArgs> for ListSecrets {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListSecretsResponse> {
    let mut secrets =
      core_config().secrets.keys().cloned().collect::<Vec<_>>();
    secrets.sort();
    Ok(secrets)
  }
}

#[cfg(test)]
mod tests {
  use reqwest::StatusCode;
  use serde_json::json;

  use super::*;

  async fn variant_error(
    variant: &str,
    params: serde_json::Value,
  ) -> mogh_error::Error {
    variant_handler(
      Extension(User::default()),
      Path(Variant {
        variant: variant.to_string(),
      }),
      Json(params),
    )
    .await
    .unwrap_err()
  }

  /// An unknown method and params which don't parse are both the
  /// caller's error, 422 (mogh_error::variant_request): it was
  /// 404 / 400 here.
  #[tokio::test]
  async fn malformed_requests_are_422() {
    let e = variant_error("GetNothing", json!({})).await;
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let e = variant_error("GetUpdate", json!({})).await;
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Aliases are methods too.
    let e = variant_error("ListDockerContainers", json!({})).await;
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
  }

  /// Every request gated on the Inspect permission which answers what
  /// Docker holds (a container, image, network or volume) masks its
  /// answer for users without Write on the resource
  /// the permission is on ([crate::helpers::inspect::inspect_for_user]):
  /// the environments hold the secrets interpolated. One answering
  /// without the mask shows them to every user with Inspect, whatever
  /// the other requests do, so a new request has to be added here.
  #[test]
  fn every_inspect_request_masks_its_answer() {
    let mut masked = Vec::new();
    let source = include_str!("docker.rs");
    for handler in source.split("\nimpl Resolve<").skip(1) {
      // Up to the end of the impl block.
      let handler = handler.split("\n}\n").next().unwrap();
      if !handler.contains(".inspect()") {
        continue;
      }
      let name = handler
        .split_once(" for ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .unwrap();
      assert!(
        handler.contains("inspect_for_user("),
        "{name} needs the Inspect permission, but doesn't mask its answer"
      );
      masked.push(name);
    }
    assert_eq!(
      masked,
      [
        "InspectContainer",
        "InspectNetwork",
        "InspectImage",
        "ListImageHistory",
        "InspectVolume",
      ]
    );
  }
}
