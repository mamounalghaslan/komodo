use std::{collections::HashMap, time::Duration};

use komodo_client::entities::{
  ResourceTarget, alerter::Alerter, resource::Resource,
  server::Server,
};
use tokio::time::{Interval, MissedTickBehavior};

use crate::state::all_resources_cache;

#[derive(Debug, Default)]
pub struct AllResourcesById {
  pub servers: HashMap<String, Server>,
  pub alerters: HashMap<String, Alerter>,
}

impl AllResourcesById {
  /// Loads every resource, the collections concurrently.
  pub async fn load() -> anyhow::Result<Self> {
    use crate::resource::get_id_to_resource_map as load;
    let (servers, alerters) =
      tokio::try_join!(load::<Server>(), load::<Alerter>())?;
    Ok(Self { servers, alerters })
  }

  /// The name of the resource `target` points to, if it exists.
  pub fn name_of(&self, target: &ResourceTarget) -> Option<&str> {
    fn name<'a, C: Default, I: Default>(
      resources: &'a HashMap<String, Resource<C, I>>,
      id: &str,
    ) -> Option<&'a str> {
      resources.get(id).map(|resource| resource.name.as_str())
    }
    match target {
      ResourceTarget::System(_) | ResourceTarget::Removed { .. } => {
        None
      }
      ResourceTarget::Server(id) => name(&self.servers, id),
      ResourceTarget::Alerter(id) => name(&self.alerters, id),
    }
  }
}

pub fn spawn_all_resources_cache_refresh_loop() {
  tokio::spawn(async move {
    let mut interval = poll_interval(Duration::from_secs(15));
    loop {
      interval.tick().await;
      refresh_all_resources_cache().await;
    }
  });
}

/// An interval for a polling loop. A pass which takes longer than
/// the period is followed by the next one a full period later, not
/// by back to back passes making up for the missed ticks.
fn poll_interval(period: Duration) -> Interval {
  let mut interval = tokio::time::interval(period);
  interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
  interval
}

pub async fn refresh_all_resources_cache() {
  let all = match AllResourcesById::load().await {
    Ok(all) => all,
    Err(e) => {
      error!("Failed to load all resources by id cache | {e:#}");
      return;
    }
  };
  all_resources_cache().store(all.into());
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn polling_loops_skip_missed_ticks() {
    let interval = poll_interval(Duration::from_secs(15));
    assert_eq!(
      interval.missed_tick_behavior(),
      MissedTickBehavior::Delay
    );
  }
}
