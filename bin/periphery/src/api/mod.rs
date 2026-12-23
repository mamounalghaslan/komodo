use command::{CommandOptions, run_komodo_standard_command};
use encoding::{EncodedJsonMessage, EncodedResponse};
use komodo_client::entities::{
  config::{GitProvider, ImageRegistry},
  stats::SystemProcess,
  update::Log,
};
use mogh_resolver::Resolve;
use periphery_client::api::{
  build::*, container::*, disk::*, docker::*, git::*, keys::*,
  poll::*, stats::*, terminal::*, *,
};
use serde::{Deserialize, Serialize};
use strum::EnumDiscriminants;
use uuid::Uuid;

use crate::{config::periphery_config, state::stats_client};

pub mod terminal;

mod build;
mod container;
mod docker;
mod git;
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
  GetLatestCommit(GetLatestCommit),

  // Config (Read)
  ListGitProviders(ListGitProviders),
  ListImageRegistries(ListImageRegistries),
  ListSecrets(ListSecrets),

  // Repo (Write)
  CloneRepo(CloneRepo),
  PullRepo(PullRepo),
  PullOrCloneRepo(PullOrCloneRepo),
  RenameRepo(RenameRepo),
  DeleteRepo(DeleteRepo),

  // Build
  GetDockerfileContentsOnHost(GetDockerfileContentsOnHost),
  WriteDockerfileContentsToHost(WriteDockerfileContentsToHost),
  Build(Build),
  CancelBuild(CancelBuild),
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

impl Resolve<Args> for ListGitProviders {
  async fn resolve(
    self,
    _: &Args,
  ) -> anyhow::Result<Vec<GitProvider>> {
    Ok(periphery_config().git_providers.clone())
  }
}

impl Resolve<Args> for ListImageRegistries {
  async fn resolve(
    self,
    _: &Args,
  ) -> anyhow::Result<Vec<ImageRegistry>> {
    Ok(periphery_config().image_registries.clone())
  }
}

//

impl Resolve<Args> for ListSecrets {
  async fn resolve(self, _: &Args) -> anyhow::Result<Vec<String>> {
    Ok(
      periphery_config()
        .secrets
        .keys()
        .cloned()
        .collect::<Vec<_>>(),
    )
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
