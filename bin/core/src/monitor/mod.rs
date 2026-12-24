use std::{collections::HashSet, sync::OnceLock, time::Duration};

use async_timing_util::{
  Timelength, get_timelength_in_ms, wait_until_timelength,
};
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use komodo_client::entities::{
  server::{Server, ServerState},
  stats::SystemStats,
};
use mogh_cache::{CacheEntry, TimeoutCache};
use mogh_error::Serror;
use periphery_client::api::{self, poll::PollStatusResponse};
use tokio::sync::OwnedMutexGuard;

use crate::{
  config::monitoring_interval,
  helpers::periphery_client,
  monitor::{alert::check_alerts, record::record_server_stats},
  resource,
  state::periphery_connections,
};

use self::helpers::insert_server_status;

pub use self::alert::{job_finished, server_deleted};

mod alert;
mod helpers;
mod record;

const ADDITIONAL_MS: u128 = 500;

/// How long a monitoring tick waits for the Servers to refresh, so one
/// slow one (eg. a hung Docker daemon) doesn't hold up the rest.
/// Leaves time before the next tick.
fn refresh_deadline(interval: Timelength) -> Duration {
  Duration::from_millis(
    (get_timelength_in_ms(interval) as u64)
      .saturating_sub(2_000)
      .max(1_000),
  )
}

pub fn spawn_monitoring_loop() {
  tokio::spawn(async move {
    let interval = monitoring_interval();
    // Each tick waits up to this for the Servers,
    // then checks alerts and records stats.
    let deadline = refresh_deadline(interval);
    refresh_all_server_cache(deadline).await;
    loop {
      let ts = (wait_until_timelength(interval, ADDITIONAL_MS).await
        - ADDITIONAL_MS) as i64;
      let refreshed = refresh_all_server_cache(deadline).await;
      tokio::join!(
        check_alerts(ts),
        record_server_stats(ts, &refreshed)
      );
    }
  });
}

/// Refreshes every Server, waiting up to `deadline`. Returns the
/// Servers refreshed in time.
async fn refresh_all_server_cache(
  deadline: Duration,
) -> HashSet<String> {
  let servers = match resource::list_all_resources_skipping_invalid::<
    Server,
  >(None)
  .await
  {
    Ok(servers) => servers,
    Err(e) => {
      error!(
        "Failed to get server list (refresh server cache) | {e:#}"
      );
      return HashSet::new();
    }
  };
  refresh_all(servers, deadline, |server| async move {
    refresh_server_cache(&server, false)
      .await
      .then_some(server.id)
  })
  .await
}

/// Refreshes each of the `servers` in a task of its own, waiting up
/// to `deadline`, so that one slow one (eg. a hung Docker daemon)
/// doesn't hold up the rest. Returns the ids `refresh` returned in
/// time: of those it refreshed rather than skipped. The ones still
/// refreshing go on in the background, and the next ticks skip them
/// until they finish (they hold their [RefreshGate]).
async fn refresh_all<F>(
  servers: Vec<Server>,
  deadline: Duration,
  mut refresh: impl FnMut(Server) -> F,
) -> HashSet<String>
where
  F: Future<Output = Option<String>> + Send + 'static,
{
  let mut refreshes = servers
    .into_iter()
    .map(|server| tokio::spawn(refresh(server)))
    .collect::<FuturesUnordered<_>>();
  let mut refreshed = HashSet::new();
  let all = async {
    while let Some(res) = refreshes.next().await {
      if let Ok(Some(id)) = res {
        refreshed.insert(id);
      }
    }
  };
  if tokio::time::timeout(deadline, all).await.is_err() {
    warn!(
      "Server monitoring | {} Server(s) still refreshing after {deadline:?}, moving on",
      refreshes.len()
    );
  }
  refreshed
}

/// Keeps the status refreshes of each Server one at a
/// time, and the background ones to one a second: the monitoring
/// loop skips a Server whose refresh is in progress or started less
/// than a second ago, while a forced refresh (eg. right after a
/// cleanup) waits for the one in progress, then refreshes anyway.
pub struct RefreshGate(TimeoutCache<String, ()>);

/// Held for the length of a refresh, see [RefreshGate::enter].
pub type RefreshGuard = OwnedMutexGuard<CacheEntry<()>>;

impl RefreshGate {
  fn new() -> RefreshGate {
    RefreshGate(TimeoutCache::new(Duration::from_secs(1)))
  }

  /// Enters the refresh of `id`, for as long as the guard is held.
  /// `None` when not `force`d and its refresh is in progress, or
  /// started less than a second ago.
  pub async fn enter(
    &self,
    id: &str,
    force: bool,
  ) -> Option<RefreshGuard> {
    let entry = self.0.get_lock(id.to_string()).await;
    let mut guard = match entry.clone().try_lock_owned() {
      Ok(guard) => guard,
      Err(_) if force => entry.lock_owned().await,
      Err(_) => return None,
    };
    if !force && guard.is_fresh() {
      return None;
    }
    // From its start: the next background refresh
    // goes ahead a second after this one started.
    guard.set(&Ok(()));
    Some(guard)
  }

  /// Forgets a deleted Server. One whose refresh is still in
  /// progress is pruned once its result is stale.
  pub async fn forget(&self, id: &str) {
    if !self.0.remove(&id.to_string()).await {
      self.0.prune().await;
    }
  }
}

fn server_refresh_gate() -> &'static RefreshGate {
  static GATE: OnceLock<RefreshGate> = OnceLock::new();
  GATE.get_or_init(RefreshGate::new)
}

/// Forgets a deleted Server's refreshes.
pub async fn forget_server(id: &str) {
  server_refresh_gate().forget(id).await
}

/// The background loop will call this with force: false,
/// which exits early if the lock is busy or it was completed too recently.
/// If force is true, it will wait on simultaneous calls, and will
/// ignore the restriction on being completed too recently.
///
/// Returns impl Future for explicit Send bound, as this function
/// calls `periphery_client` which in some paths calls back this function `refresh_server_cache`.
/// While infinite recursion is prevented, the compiler needs some help to know the Send bound.
///
/// Clippy is not aware of this requirement, so the `manual_async_fn` lint is allowed here.
#[allow(clippy::manual_async_fn)]
/// Returns whether it refreshed the status, rather than returning
/// early.
pub fn refresh_server_cache(
  server: &Server,
  force: bool,
) -> impl Future<Output = bool> + Send + '_ {
  async move {
    let Some(_gate) =
      server_refresh_gate().enter(&server.id, force).await
    else {
      return false;
    };

    // Handle server disabled
    if !server.config.enabled {
      insert_server_status(
        server,
        ServerState::Disabled,
        None,
        None,
        None,
        None,
        None,
      )
      .await;
      periphery_connections().remove(&server.id).await;
      return true;
    }

    let periphery = match periphery_client(server).await {
      Ok(periphery) => periphery,
      Err(e) => {
        insert_server_status(
          server,
          ServerState::NotOk,
          None,
          None,
          None,
          None,
          Serror::from(&e),
        )
        .await;
        return true;
      }
    };

    let PollStatusResponse {
      periphery_info,
      system_info,
      system_stats,
      mut docker,
      docker_error,
    } = match periphery
      .request(api::poll::PollStatus {
        include_stats: server.config.stats_monitoring,
        include_docker: true,
      })
      .await
    {
      Ok(info) => info,
      Err(e) => {
        insert_server_status(
          server,
          ServerState::NotOk,
          None,
          None,
          None,
          None,
          Serror::from(&e),
        )
        .await;
        return true;
      }
    };

    if let Some(docker) = &mut docker {
      docker.containers.iter_mut().for_each(|container| {
        container.server_id = Some(server.id.clone());
        container.server_name = Some(server.name.clone());
      });
    }

    // Reached, but its Docker didn't list the containers: shown on
    // the Server, which stays Ok (its stats and the rest still work).
    let docker_error = docker_error.map(|e| {
      Serror::from(
        &anyhow::Error::msg(e)
          .context("Periphery failed to list the Docker containers"),
      )
    });

    insert_server_status(
      server,
      ServerState::Ok,
      Some(periphery_info),
      Some(system_info),
      system_stats.map(|stats| filter_volumes(server, stats)),
      docker,
      docker_error,
    )
    .await;

    true
  }
}

fn filter_volumes(
  server: &Server,
  mut stats: SystemStats,
) -> SystemStats {
  stats.disks.retain(|disk| {
    // Always filter out volume mounts
    !disk.mount.starts_with("/var/lib/docker/volumes")
    // Filter out any that were declared to ignore in server config
      && !server
        .config
        .ignore_mounts
        .iter()
        .any(|mount| disk.mount.starts_with(mount))
  });
  stats
}

#[cfg(test)]
mod tests {
  use database::mungos::mongodb::bson::doc;
  use komodo_client::entities::{
    docker::{DockerLists, container::ContainerListItem},
    stats::SystemStats,
  };

  use crate::{disk::tests::Agent, state::server_status_cache};

  use super::*;

  /// A Server whose Docker can't be reached stays connected: the poll
  /// goes on, says why there are no containers, and its stats are
  /// recorded like any other's. An agent without any Docker reports
  /// no error.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn stats_are_recorded_without_docker() {
    let db =
      crate::state::init_test_db_client("poll_without_docker").await;
    for (id, docker_error) in [
      ("docker-down", Some(String::from("connection refused"))),
      ("no-docker", None),
    ] {
      let mut server = Server {
        id: id.to_string(),
        name: id.to_string(),
        ..Default::default()
      };
      server.config.enabled = true;
      let agent = Agent::connect(&server).await;
      *agent.poll.lock().unwrap() = Some(
        serde_json::to_value(PollStatusResponse {
          periphery_info: Default::default(),
          system_info: Default::default(),
          system_stats: Some(SystemStats {
            cpu_perc: 12.5,
            ..Default::default()
          }),
          docker: None,
          docker_error: docker_error.clone(),
        })
        .unwrap(),
      );
      assert!(refresh_server_cache(&server, true).await);

      let status =
        server_status_cache().get(&server.id).await.unwrap();
      assert_eq!(status.state, ServerState::Ok);
      assert!(status.docker.is_none());
      assert_eq!(status.err.is_some(), docker_error.is_some());

      record::record_server_stats(1, &[id.to_string()].into()).await;
      let recorded = db
        .stats
        .find_one(doc! { "sid": id })
        .await
        .unwrap()
        .expect("no stats recorded");
      assert_eq!(recorded.cpu_perc, 12.5);
    }
    db.db.drop().await.unwrap();
  }

  /// A Periphery before v2.4 answers no `docker_error`.
  #[test]
  fn poll_answers_without_a_docker_error_are_read() {
    let answer = PollStatusResponse {
      periphery_info: Default::default(),
      system_info: Default::default(),
      system_stats: None,
      docker: Some(DockerLists::default()),
      docker_error: Some(String::from("connection refused")),
    };
    let mut json = serde_json::to_value(&answer).unwrap();
    json
      .as_object_mut()
      .unwrap()
      .remove("docker_error")
      .unwrap();
    let answer: PollStatusResponse =
      serde_json::from_value(json).unwrap();
    assert!(answer.docker.is_some());
    assert!(answer.docker_error.is_none());
  }

  /// A Periphery of 2.4 also answers what is gone since: the compose
  /// projects, and whether its terminals are off. The project of a
  /// container is on the container.
  #[test]
  fn the_poll_answer_of_2_4_is_read() {
    let answer = PollStatusResponse {
      periphery_info: Default::default(),
      system_info: Default::default(),
      system_stats: None,
      docker: Some(DockerLists {
        containers: vec![ContainerListItem {
          name: String::from("shop-web-1"),
          compose_project: Some(String::from("shop")),
          ..Default::default()
        }],
        ..Default::default()
      }),
      docker_error: None,
    };
    let mut json = serde_json::to_value(&answer).unwrap();
    json["periphery_info"]["terminals_disabled"] = false.into();
    json["periphery_info"]["container_terminals_disabled"] =
      true.into();
    json["docker"]["projects"] = serde_json::json!([{
      "name": "shop",
      "status": "running(1)",
      "compose_files": ["/opt/shop/compose.yaml"],
    }]);
    let read: PollStatusResponse =
      serde_json::from_value(json).unwrap();
    assert_eq!(read.docker, answer.docker);
  }

  /// A Server's refreshes go one at a time, the background ones at
  /// most once a second, while forced ones wait for the one in
  /// progress and then go ahead.
  #[tokio::test(start_paused = true)]
  async fn refreshes_go_one_at_a_time_and_once_a_second() {
    let gate = RefreshGate::new();
    let first = gate.enter("s", false).await;
    assert!(first.is_some());
    // In progress: the loop skips it, other Servers go on.
    assert!(gate.enter("s", false).await.is_none());
    assert!(gate.enter("other", false).await.is_some());
    // A forced refresh waits for it.
    assert!(
      tokio::time::timeout(
        Duration::from_millis(100),
        gate.enter("s", true)
      )
      .await
      .is_err()
    );
    drop(first);
    // Started less than a second ago: skipped, unless forced.
    assert!(gate.enter("s", false).await.is_none());
    assert!(gate.enter("s", true).await.is_some());
    tokio::time::advance(Duration::from_millis(1_001)).await;
    assert!(gate.enter("s", false).await.is_some());
  }

  /// A deleted Server leaves nothing behind, also when its
  /// refresh was in progress at the delete.
  #[tokio::test(start_paused = true)]
  async fn deleted_servers_are_forgotten() {
    let gate = RefreshGate::new();
    drop(gate.enter("deleted", false).await);
    assert_eq!(gate.0.len().await, 1);
    gate.forget("deleted").await;
    assert!(gate.0.is_empty().await);

    let refreshing = gate.enter("busy", false).await;
    gate.forget("busy").await;
    assert_eq!(gate.0.len().await, 1);
    drop(refreshing);
    tokio::time::advance(Duration::from_millis(1_001)).await;
    gate.forget("busy").await;
    assert!(gate.0.is_empty().await);
  }
}
