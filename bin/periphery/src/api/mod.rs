use command::{CommandOptions, run_komodo_standard_command};
use encoding::{EncodedJsonMessage, EncodedResponse};
use komodo_client::entities::{stats::SystemProcess, update::Log};
use mogh_resolver::Resolve;
use periphery_client::api::{
  container::*, disk::*, docker::*, keys::*, poll::*, stats::*,
  terminal::*, *,
};
use serde::{Deserialize, Serialize};
use strum::EnumDiscriminants;
use uuid::Uuid;

use crate::state::stats_client;

pub mod terminal;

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
#[strum_discriminants(name(PeripheryRequestVariant))]
#[args(Args)]
#[response(EncodedResponse<EncodedJsonMessage>)]
#[error(anyhow::Error)]
#[serde(tag = "type", content = "params")]
#[allow(clippy::enum_variant_names, clippy::large_enum_variant)]
pub enum PeripheryRequest {
  // Stats / Info (Read)
  PollStatus(PollStatus),
  GetHealth(GetHealth),
  GetVersion(GetVersion),
  GetSystemProcesses(GetSystemProcesses),

  // Build cache (Write)
  PruneBuilders(PruneBuilders),
  PruneBuildx(PruneBuildx),

  // Container (Read)
  InspectContainer(InspectContainer),
  GetContainerLog(GetContainerLog),
  GetContainerLogSearch(GetContainerLogSearch),
  GetContainerStats(GetContainerStats),

  // Container (Write)
  StartContainer(StartContainer),
  RestartContainer(RestartContainer),
  PauseContainer(PauseContainer),
  UnpauseContainer(UnpauseContainer),
  StopContainer(StopContainer),
  StartAllContainers(StartAllContainers),
  RestartAllContainers(RestartAllContainers),
  PauseAllContainers(PauseAllContainers),
  UnpauseAllContainers(UnpauseAllContainers),
  StopAllContainers(StopAllContainers),
  RemoveContainer(RemoveContainer),
  PruneContainers(PruneContainers),

  // Networks (Read)
  InspectNetwork(InspectNetwork),

  // Networks (Write)
  CreateNetwork(CreateNetwork),
  DeleteNetwork(DeleteNetwork),
  PruneNetworks(PruneNetworks),

  // Image (Read)
  InspectImage(InspectImage),
  ImageHistory(ImageHistory),

  // Image (Write)
  DeleteImage(DeleteImage),
  PruneImages(PruneImages),

  // Volume (Read)
  InspectVolume(InspectVolume),

  // Volume (Write)
  DeleteVolume(DeleteVolume),
  PruneVolumes(PruneVolumes),

  // All in one (Write)
  PruneSystem(PruneSystem),

  // Disk (Read)
  ScanDisk(ScanDisk),

  // Disk (Write)
  CleanDisk(CleanDisk),

  // Terminal
  ListTerminals(ListTerminals),
  CreateServerTerminal(CreateServerTerminal),
  CreateContainerExecTerminal(CreateContainerExecTerminal),
  CreateContainerAttachTerminal(CreateContainerAttachTerminal),
  DeleteTerminal(DeleteTerminal),
  DeleteAllTerminals(DeleteAllTerminals),
  ConnectTerminal(ConnectTerminal),
  DisconnectTerminal(DisconnectTerminal),
  ExecuteTerminal(ExecuteTerminal),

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

//

impl Resolve<Args> for PruneSystem {
  #[instrument(
    "PruneSystem",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core
    )
  )]
  async fn resolve(self, args: &Args) -> anyhow::Result<Log> {
    let command = String::from("docker system prune -a -f --volumes");
    Ok(
      run_komodo_standard_command(
        "Prune System",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}
