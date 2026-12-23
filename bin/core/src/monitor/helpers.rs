use komodo_client::entities::{
  deployment::{Deployment, DeploymentState},
  docker::DockerLists,
  repo::Repo,
  server::{PeripheryInformation, Server, ServerState},
  stack::{Stack, StackState},
  stats::{SystemInformation, SystemStats},
};
use mogh_error::Serror;

use crate::state::{
  CachedDeploymentStatus, CachedRepoStatus, CachedServerStatus,
  CachedStackStatus, History, deployment_status_cache,
  repo_status_cache, server_status_cache, stack_status_cache,
};

/// Writes the Server status to the cache.
#[allow(clippy::too_many_arguments)]
pub async fn insert_server_status(
  server: &Server,
  state: ServerState,
  periphery_info: Option<PeripheryInformation>,
  system_info: Option<SystemInformation>,
  system_stats: Option<SystemStats>,
  docker: Option<DockerLists>,
  err: impl Into<Option<Serror>>,
) {
  server_status_cache()
    .insert(
      server.id.clone(),
      CachedServerStatus {
        id: server.id.clone(),
        state,
        periphery_info,
        system_info,
        system_stats,
        docker,
        err: err.into(),
      }
      .into(),
    )
    .await;
}

pub async fn insert_stack_status(curr: CachedStackStatus) {
  stack_status_cache()
    .insert(curr.id.clone(), History { curr }.into())
    .await;
}

pub async fn insert_deployment_status(curr: CachedDeploymentStatus) {
  deployment_status_cache()
    .insert(curr.id.clone(), History { curr }.into())
    .await;
}

pub async fn insert_stacks_status_unknown(stacks: Vec<Stack>) {
  for stack in stacks {
    insert_stack_status(CachedStackStatus {
      id: stack.id,
      state: StackState::Unknown,
      lifecycle_state: StackState::Unknown,
      services: Vec::new(),
    })
    .await;
  }
}

pub async fn insert_deployments_status_unknown(
  deployments: Vec<Deployment>,
) {
  for deployment in deployments {
    insert_deployment_status(CachedDeploymentStatus {
      id: deployment.id,
      state: DeploymentState::Unknown,
      lifecycle_state: DeploymentState::Unknown,
      container: None,
      service: None,
      image_digests: None,
    })
    .await;
  }
}

pub async fn insert_repos_status_unknown(repos: Vec<Repo>) {
  let status_cache = repo_status_cache();
  for repo in repos {
    status_cache
      .insert(repo.id.clone(), CachedRepoStatus::default().into())
      .await;
  }
}
