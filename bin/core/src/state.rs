use std::sync::{Arc, OnceLock};

use anyhow::{Context, anyhow};
use arc_swap::ArcSwap;
use komodo_client::entities::{
  build::BuildState,
  docker::DockerLists,
  repo::RepoState,
  server::{PeripheryInformation, ServerState},
  stats::{SystemInformation, SystemStats},
};
use mogh_cache::CloneCache;

use crate::{
  config::core_config,
  connection::PeripheryConnections,
  helpers::{
    action_state::ActionStates, all_resources::AllResourcesById,
    builder::BuilderUsage,
  },
};

static DB_CLIENT: OnceLock<database::Client> = OnceLock::new();

pub fn db_client() -> &'static database::Client {
  DB_CLIENT.get().unwrap_or_else(|| {
    error!(
      "FATAL: db_client accessed before initialized | Ensure init_db_client() is called during startup | Exiting..."
    );
    std::process::exit(1)
  })
}

/// For an ignored test running Core's own code (which reads
/// [db_client]) against the throwaway MongoDB at
/// `KOMODO_TEST_MONGO_URI`: a database of its own (`name`, emptied
/// first) with Komodo's collections and indexes. The client is bound
/// to the runtime of the test which makes it (its connections end
/// with it), so one test of a run does this: it panics when the
/// client is set already.
#[cfg(test)]
pub async fn init_test_db_client(
  name: &str,
) -> &'static database::Client {
  let db = crate::helpers::index_use::live_database(name).await;
  let client = database::Client::from_database(db)
    .await
    .expect("Failed to create the collections");
  if DB_CLIENT.set(client).is_err() {
    panic!("db_client was set already: one test of a run sets it");
  }
  db_client()
}

/// Must be called in app startup sequence.
pub async fn init_db_client() {
  let init = async {
    let client = database::Client::new(&core_config().database)
      .await
      .context("failed to initialize database client")?;
    DB_CLIENT.set(client).map_err(|_| {
    anyhow!(
      "db_client initialized more than once - this should not happen"
    )
  })?;
    anyhow::Ok(())
  }
  .await;
  if let Err(e) = init {
    error!(
      "FATAL: Failed to initialize database::Client | {e:#} | Exiting..."
    );
    std::process::exit(1)
  }
}

/// server id => connection
pub fn periphery_connections() -> &'static PeripheryConnections {
  #[cfg(test)]
  if let Some(own) = own_periphery_connections::current() {
    return own;
  }
  static CONNECTIONS: OnceLock<PeripheryConnections> =
    OnceLock::new();
  CONNECTIONS.get_or_init(Default::default)
}

/// Periphery connections of a test's own, in place of the ones the
/// tests share ([periphery_connections]).
#[cfg(test)]
pub mod own_periphery_connections {
  use std::cell::Cell;

  use crate::connection::PeripheryConnections;

  thread_local! {
    static OWN: Cell<Option<&'static PeripheryConnections>> =
      const { Cell::new(None) };
  }

  /// While held, [super::periphery_connections] gives the test which
  /// took it Periphery connections of its own.
  #[must_use]
  pub struct Own;

  impl Drop for Own {
    fn drop(&mut self) {
      OWN.with(|own| own.set(None));
    }
  }

  /// Gives the test which calls it Periphery connections of its own,
  /// on its thread, where a `#[tokio::test]` runs all its tasks. A
  /// test with paused time needs them: while it waits a moment for
  /// the lock of the shared ones, which another test holds, its
  /// runtime is idle, so its time jumps ahead to its next timer.
  pub fn take() -> Own {
    let own: &'static PeripheryConnections =
      Box::leak(Box::default());
    OWN.with(|cell| cell.set(Some(own)));
    Own
  }

  pub(super) fn current() -> Option<&'static PeripheryConnections> {
    OWN.with(|own| own.get())
  }
}

pub fn action_states() -> &'static ActionStates {
  static ACTION_STATES: OnceLock<ActionStates> = OnceLock::new();
  ACTION_STATES.get_or_init(ActionStates::default)
}

#[derive(Default, Clone, Debug)]
pub struct CachedServerStatus {
  pub id: String,
  pub state: ServerState,
  pub periphery_info: Option<PeripheryInformation>,
  pub system_info: Option<SystemInformation>,
  pub system_stats: Option<SystemStats>,
  pub docker: Option<DockerLists>,
  /// Store the error in reaching periphery
  pub err: Option<mogh_error::Serror>,
}

pub type ServerStatusCache =
  CloneCache<String, Arc<CachedServerStatus>>;

pub fn server_status_cache() -> &'static ServerStatusCache {
  static SERVER_STATUS_CACHE: OnceLock<ServerStatusCache> =
    OnceLock::new();
  SERVER_STATUS_CACHE.get_or_init(Default::default)
}

pub type BuildStateCache = CloneCache<String, BuildState>;

pub fn build_state_cache() -> &'static BuildStateCache {
  static BUILD_STATE_CACHE: OnceLock<BuildStateCache> =
    OnceLock::new();
  BUILD_STATE_CACHE.get_or_init(Default::default)
}

#[derive(Default, Clone, Debug)]
pub struct CachedRepoStatus {
  pub latest_hash: Option<String>,
  pub latest_message: Option<String>,
  /// When the commit was read from Periphery (ms), 0 if never.
  pub checked_at: i64,
  /// The Repo's `info.last_pulled_at` when the commit was read: a
  /// Clone / Pull run by Komodo since changes it.
  pub pulled_at: i64,
}

pub type RepoStatusCache = CloneCache<String, Arc<CachedRepoStatus>>;

pub fn repo_status_cache() -> &'static RepoStatusCache {
  static REPO_STATUS_CACHE: OnceLock<RepoStatusCache> =
    OnceLock::new();
  REPO_STATUS_CACHE.get_or_init(Default::default)
}

pub type RepoStateCache = CloneCache<String, RepoState>;

pub fn repo_state_cache() -> &'static RepoStateCache {
  static REPO_STATE_CACHE: OnceLock<RepoStateCache> = OnceLock::new();
  REPO_STATE_CACHE.get_or_init(Default::default)
}

/// Store all resources in local cache for fast lookup
pub fn all_resources_cache() -> &'static ArcSwap<AllResourcesById> {
  static ALL_RESOURCES: OnceLock<ArcSwap<AllResourcesById>> =
    OnceLock::new();
  ALL_RESOURCES.get_or_init(Default::default)
}

/// Maps Builder id => downstream count map (eg server id => active count)
type BuilderUsageCache = CloneCache<String, Arc<BuilderUsage>>;

/// For builders with multiple downstream machines to choose.
/// Stores active build count for each downstream.
/// Maps Builder id => downstream count map
pub fn builder_usage_cache() -> &'static BuilderUsageCache {
  static BUILDER_USAGE_CACHE: OnceLock<BuilderUsageCache> =
    OnceLock::new();
  BUILDER_USAGE_CACHE.get_or_init(Default::default)
}
