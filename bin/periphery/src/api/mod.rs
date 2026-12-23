use encoding::{EncodedJsonMessage, EncodedResponse};
use komodo_client::entities::stats::SystemProcess;
use mogh_resolver::Resolve;
use periphery_client::api::{
  container::*, disk::*, docker::*, keys::*, poll::*, stats::*, *,
};
use serde::{Deserialize, Serialize};
use strum::EnumDiscriminants;
use uuid::Uuid;

use crate::state::stats_client;

mod container;
mod docker;
mod keys;
mod poll;

#[derive(Debug)]
pub struct Args {
  pub core: String,
  /// The execution id.
  /// Unique for every /execute call.
  pub id: Uuid,
}

#[derive(
  Serialize, Deserialize, Debug, Clone, Resolve, EnumDiscriminants,
)]
#[strum_discriminants(
  name(PeripheryRequestVariant),
  derive(strum::VariantNames)
)]
#[args(Args)]
#[response(EncodedResponse<EncodedJsonMessage>)]
#[error(anyhow::Error)]
#[serde(tag = "type", content = "params")]
#[allow(clippy::enum_variant_names, clippy::large_enum_variant)]
/// Everything Core can ask of this Periphery. It looks, it deletes what
/// a disk scan found ([CleanDisk]), and it changes keys. Nothing here
/// starts, stops, creates or runs anything.
pub enum PeripheryRequest {
  // Stats / Info (Read)
  PollStatus(PollStatus),
  GetHealth(GetHealth),
  GetVersion(GetVersion),
  GetSystemProcesses(GetSystemProcesses),

  // Container (Read)
  InspectContainer(InspectContainer),
  GetContainerLog(GetContainerLog),
  GetContainerLogSearch(GetContainerLogSearch),
  GetContainerStats(GetContainerStats),

  // Networks (Read)
  InspectNetwork(InspectNetwork),

  // Image (Read)
  InspectImage(InspectImage),
  ImageHistory(ImageHistory),

  // Volume (Read)
  InspectVolume(InspectVolume),

  // Disk (Read)
  ScanDisk(ScanDisk),

  // Disk (Write)
  CleanDisk(CleanDisk),

  // Keys
  BeginPrivateKeyRotation(BeginPrivateKeyRotation),
  CommitPrivateKeyRotation(CommitPrivateKeyRotation),
  RotateCorePublicKey(RotateCorePublicKey),
  PrepareCorePublicKeyRotation(PrepareCorePublicKeyRotation),
  CommitCorePublicKeyRotation(CommitCorePublicKeyRotation),
  AbortCorePublicKeyRotation(AbortCorePublicKeyRotation),
}

//

impl Resolve<Args> for GetHealth {
  async fn resolve(
    self,
    _: &Args,
  ) -> anyhow::Result<GetHealthResponse> {
    Ok(GetHealthResponse {})
  }
}

//

impl Resolve<Args> for GetVersion {
  async fn resolve(
    self,
    _: &Args,
  ) -> anyhow::Result<GetVersionResponse> {
    Ok(GetVersionResponse {
      version: env!("CARGO_PKG_VERSION").to_string(),
    })
  }
}

//

impl Resolve<Args> for GetSystemProcesses {
  async fn resolve(
    self,
    _: &Args,
  ) -> anyhow::Result<Vec<SystemProcess>> {
    Ok(stats_client().read().await.get_processes())
  }
}

//

impl Resolve<Args> for ScanDisk {
  #[instrument(
    "ScanDisk",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core
    )
  )]
  async fn resolve(
    self,
    args: &Args,
  ) -> anyhow::Result<ScanDiskResponse> {
    crate::disk::scan().await
  }
}

impl Resolve<Args> for CleanDisk {
  #[instrument(
    "CleanDisk",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
      items = self.items.len(),
    )
  )]
  async fn resolve(
    self,
    args: &Args,
  ) -> anyhow::Result<CleanDiskResponse> {
    crate::disk::clean::clean(self.items).await
  }
}

#[cfg(test)]
mod tests {
  use strum::VariantNames as _;

  use super::*;

  /// The promise to the teams whose servers this runs on. A request
  /// added here can do what none of these does: change the list only
  /// on purpose.
  #[test]
  fn the_agent_only_does_this() {
    assert_eq!(
      PeripheryRequestVariant::VARIANTS,
      [
        // It looks.
        "PollStatus",
        "GetHealth",
        "GetVersion",
        "GetSystemProcesses",
        "InspectContainer",
        "GetContainerLog",
        "GetContainerLogSearch",
        "GetContainerStats",
        "InspectNetwork",
        "InspectImage",
        "ImageHistory",
        "InspectVolume",
        "ScanDisk",
        // It deletes, by id, what is still unused.
        "CleanDisk",
        // It changes its own key, and the key it knows Core by.
        "BeginPrivateKeyRotation",
        "CommitPrivateKeyRotation",
        "RotateCorePublicKey",
        "PrepareCorePublicKeyRotation",
        "CommitCorePublicKeyRotation",
        "AbortCorePublicKeyRotation",
      ]
    );
  }
}
