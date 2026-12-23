//! # Action State Management
//!
//! This module provides thread-safe state management for resource exections.
//! It prevents concurrent execution of exections on the same resource using
//! a Mutex-based locking mechanism with RAII guards.
//!
//! ## Safety
//!
//! - Uses RAII pattern to ensure locks are always released
//! - Handles lock poisoning gracefully
//! - Prevents race conditions through per-resource locks
//! - No deadlock risk: each resource has independent locks

use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use komodo_client::{
  busy::Busy, entities::server::ServerActionState,
};
use mogh_cache::CloneCache;

#[derive(Default)]
pub struct ActionStates {
  pub server: CloneCache<String, Arc<ActionState<ServerActionState>>>,
}

/// Thread-safe state container for resource executions.
///
/// Uses a Mutex to prevent concurrent executions and provides
/// RAII-based locking through [OwnedUpdateGuard].
///
/// # Safety
///
/// - Each resource has its own ActionState instance
/// - State is reset to default when the [OwnedUpdateGuard] is dropped
/// - Lock poisoning error handling is handled gracefully with anyhow::Error
#[derive(Default)]
pub struct ActionState<States: Default + Send + 'static>(
  Mutex<States>,
);

impl<States: Default + Busy + Copy + Send + 'static>
  ActionState<States>
{
  pub fn get(&self) -> anyhow::Result<States> {
    Ok(
      *self
        .0
        .lock()
        .map_err(|e| anyhow!("Action state lock poisoned | {e:?}"))?,
    )
  }

  pub fn busy(&self) -> anyhow::Result<bool> {
    Ok(
      self
        .0
        .lock()
        .map_err(|e| anyhow!("Action state lock poisoned | {e:?}"))?
        .busy(),
    )
  }

  /// Refused while the resource is busy, otherwise runs `update_fn`
  /// on the states. The guard runs `return_fn` on them when it is
  /// dropped. It can be handed on to the task that does the work.
  pub fn update_owned(
    self: Arc<Self>,
    update_fn: impl Fn(&mut States),
    return_fn: impl Fn(&mut States) + Send + Sync + 'static,
  ) -> anyhow::Result<OwnedUpdateGuard<States>> {
    let mut states = self
      .0
      .lock()
      .map_err(|e| anyhow!("Action state lock poisoned | {e:?}"))?;
    if states.busy() {
      return Err(anyhow!("Resource is busy"));
    }
    update_fn(&mut *states);
    drop(states);
    Ok(OwnedUpdateGuard(self, Box::new(return_fn)))
  }
}

/// Gives the states back when it is dropped, however the work which
/// held it ended.
pub struct OwnedUpdateGuard<States: Default + Send + 'static>(
  Arc<ActionState<States>>,
  Box<dyn Fn(&mut States) + Send + Sync>,
);

impl<States: Default + Send + 'static> Drop
  for OwnedUpdateGuard<States>
{
  fn drop(&mut self) {
    match self.0.0.lock() {
      Ok(mut states) => (self.1)(&mut *states),
      Err(e) => {
        error!("CRITICAL: an action state lock is poisoned | {e:?}")
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The task which holds the guard may end in any way.
  #[tokio::test]
  async fn an_owned_guard_gives_the_states_back_after_a_panic() {
    let state = Arc::new(ActionState::<ServerActionState>::default());
    let reserve = || {
      state.clone().update_owned(
        |state| state.scanning_disk = true,
        |state| state.scanning_disk = false,
      )
    };
    let guard = reserve().unwrap();
    assert!(state.get().unwrap().scanning_disk);
    assert!(reserve().is_err());
    let task = tokio::spawn(async move {
      let _guard = guard;
      panic!("on purpose");
    });
    assert!(task.await.is_err());
    assert!(!state.busy().unwrap());
    drop(reserve().unwrap());
    assert!(!state.busy().unwrap());
  }
}
