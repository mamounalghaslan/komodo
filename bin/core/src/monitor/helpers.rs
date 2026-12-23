use komodo_client::entities::{
  docker::DockerLists,
  server::{PeripheryInformation, Server, ServerState},
  stats::{SystemInformation, SystemStats},
};
use mogh_error::Serror;

use crate::state::{CachedServerStatus, server_status_cache};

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
