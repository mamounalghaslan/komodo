use crate::entities::update::Update;
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use typeshare::typeshare;

use super::{BatchExecutionResponse, KomodoExecuteRequest};

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/DeployStack",
  description = "Deploys the target stack.",
  request_body(content = DeployStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn deploy_stack() {}

/// Deploys the target stack. `docker compose up`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct DeployStack {
  /// Id or name
  pub stack: String,
  /// Filter to only deploy specific services.
  /// If empty, will deploy all services.
  ///
  /// Note. For Swarm mode Stacks, this field is not supported and will be ignored.
  #[serde(default)]
  pub services: Vec<String>,
  /// Override the default termination max time.
  /// Only used if the stack needs to be taken down first.
  pub stop_time: Option<i32>,
  /// Override the Stack's `auto_pull` for this run only.
  /// If null, the Stack config is used.
  pub auto_pull: Option<bool>,
  /// Override the Stack's `force_recreate` for this run only.
  /// If null, the Stack config is used.
  pub force_recreate: Option<bool>,
  /// Override the Stack's `destroy_before_deploy` for this run only.
  /// If null, the Stack config is used.
  pub destroy_before_deploy: Option<bool>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/BatchDeployStack",
  description = "Deploys multiple Stacks in parallel that match pattern.",
  request_body(content = BatchDeployStack),
  responses(
    (status = 200, description = "The batch execution response", body = [super::BatchExecutionResponseItem]),
  ),
)]
pub fn batch_deploy_stack() {}

/// Deploys multiple Stacks in parallel that match pattern. Response: [BatchExecutionResponse].
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(BatchExecutionResponse)]
#[error(mogh_error::Error)]
pub struct BatchDeployStack {
  /// Id or name or wildcard pattern or regex.
  /// Supports multiline and comma delineated combinations of the above.
  ///
  /// Example:
  /// ```text
  /// # match all foo-* stacks
  /// foo-*
  /// # add some more
  /// extra-stack-1, extra-stack-2
  /// ```
  pub pattern: String,

  /// Filter matches by tag.
  /// If empty, skips tag filtering.
  #[serde(default)]
  pub tags: Vec<String>,
  /// Override the Stack's `auto_pull` for this run only.
  /// If null, the Stack config is used.
  pub auto_pull: Option<bool>,
  /// Override the Stack's `force_recreate` for this run only.
  /// If null, the Stack config is used.
  pub force_recreate: Option<bool>,
  /// Override the Stack's `destroy_before_deploy` for this run only.
  /// If null, the Stack config is used.
  pub destroy_before_deploy: Option<bool>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/DeployStackIfChanged",
  description = "Checks deployed contents vs latest contents and deploys if changed.",
  request_body(content = DeployStackIfChanged),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn deploy_stack_if_changed() {}

/// Checks deployed contents vs latest contents,
/// and only if any changes found
/// will `docker compose up`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct DeployStackIfChanged {
  /// Id or name
  pub stack: String,
  /// Override the default termination max time.
  /// Only used if the stack needs to be taken down first.
  pub stop_time: Option<i32>,
  /// Override the Stack's `auto_pull` for this run only.
  /// If null, the Stack config is used.
  pub auto_pull: Option<bool>,
  /// Override the Stack's `force_recreate` for this run only.
  /// If null, the Stack config is used.
  pub force_recreate: Option<bool>,
  /// Override the Stack's `destroy_before_deploy` for this run only.
  /// If null, the Stack config is used.
  pub destroy_before_deploy: Option<bool>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/BatchDeployStackIfChanged",
  description = "Deploys multiple Stacks if changed in parallel that match pattern.",
  request_body(content = BatchDeployStackIfChanged),
  responses(
    (status = 200, description = "The batch execution response", body = [super::BatchExecutionResponseItem]),
  ),
)]
pub fn batch_deploy_stack_if_changed() {}

/// Deploys multiple Stacks if changed in parallel that match pattern. Response: [BatchExecutionResponse].
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(BatchExecutionResponse)]
#[error(mogh_error::Error)]
pub struct BatchDeployStackIfChanged {
  /// Id or name or wildcard pattern or regex.
  /// Supports multiline and comma delineated combinations of the above.
  ///
  /// Example:
  /// ```text
  /// # match all foo-* stacks
  /// foo-*
  /// # add some more
  /// extra-stack-1, extra-stack-2
  /// ```
  pub pattern: String,

  /// Filter matches by tag.
  /// If empty, skips tag filtering.
  #[serde(default)]
  pub tags: Vec<String>,
  /// Override the Stack's `auto_pull` for this run only.
  /// If null, the Stack config is used.
  pub auto_pull: Option<bool>,
  /// Override the Stack's `force_recreate` for this run only.
  /// If null, the Stack config is used.
  pub force_recreate: Option<bool>,
  /// Override the Stack's `destroy_before_deploy` for this run only.
  /// If null, the Stack config is used.
  pub destroy_before_deploy: Option<bool>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/CancelStackDeploy",
  description = "Cancels the deploy of the target stack.",
  request_body(content = CancelStackDeploy),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn cancel_stack_deploy() {}

/// Cancels the deploy of the target stack
/// ([DeployStack] / [DeployStackIfChanged]).
/// Only does anything if the stack is `deploying` when called.
/// Response: [Update]
///
/// The step the deploy is on is stopped: its processes get `SIGTERM`,
/// and `SIGKILL` after 10 seconds if they still run. The steps after
/// it don't run. Nothing is rolled back:
/// - Cancelled during the pre deploy command, `docker compose build`
///   or `pull`, the running services are left as they are.
/// - Cancelled during `docker compose up`, services can be left
///   down. Compose replaces the changed services one by one (stops
///   and removes each old container) before it starts them: one it
///   created or replaced but did not start yet is left with a new
///   container which does not run, the one it was replacing with its
///   old container stopped, and one it did not get to keeps its old
///   container. Compose leaves the new container of the one it was
///   replacing under a temporary name (`<id>_<container name>`),
///   which the deploy removes, so that the next deploy brings the
///   service up under its own name. With `destroy_before_deploy`,
///   the services are down already when `docker compose up` starts.
/// - Cancelled during the post deploy command, the services run the
///   new version and are recorded as deployed. The deploy still ends
///   as cancelled.
/// - In Swarm mode, cancelled while the old stack is removed (with
///   `destroy_before_deploy`, or when the project name changed), the
///   stack is left removed.
///
/// The deploy's Update shows the steps which ran.
///
/// The Update of the cancel completes once the deploy is over (the
/// stack can be deployed again), successful when it stopped the
/// deploy. Needs Periphery v2.4.0 or newer on the Server: with an
/// older one the cancel fails, and the deploy goes on.
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct CancelStackDeploy {
  /// Id or name
  pub stack: String,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/PullStack",
  description = "Pulls images for the target stack.",
  request_body(content = PullStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn pull_stack() {}

/// Pulls images for the target stack. `docker compose pull`. Response: [Update]
///
/// Passes `--ignore-buildable`, so services with a `build` section
/// are skipped rather than failing the pull.
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct PullStack {
  /// Id or name
  pub stack: String,
  /// Filter to only pull specific services.
  /// If empty, will pull all services.
  #[serde(default)]
  pub services: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/BatchPullStack",
  description = "Pulls multiple Stacks in parallel that match pattern.",
  request_body(content = BatchPullStack),
  responses(
    (status = 200, description = "The batch execution response", body = [super::BatchExecutionResponseItem]),
  ),
)]
pub fn batch_pull_stack() {}

/// Pulls multiple Stacks in parallel that match pattern. Response: [BatchExecutionResponse].
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(BatchExecutionResponse)]
#[error(mogh_error::Error)]
pub struct BatchPullStack {
  /// Id or name or wildcard pattern or regex.
  /// Supports multiline and comma delineated combinations of the above.
  ///
  /// Example:
  /// ```text
  /// # match all foo-* stacks
  /// foo-*
  /// # add some more
  /// extra-stack-1, extra-stack-2
  /// ```
  pub pattern: String,

  /// Filter matches by tag.
  /// If empty, skips tag filtering.
  #[serde(default)]
  pub tags: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/StartStack",
  description = "Starts the target stack.",
  request_body(content = StartStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn start_stack() {}

/// Starts the target stack. `docker compose start`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct StartStack {
  /// Id or name
  pub stack: String,
  /// Filter to only start specific services.
  /// If empty, will start all services.
  #[serde(default)]
  pub services: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/RestartStack",
  description = "Restarts the target stack.",
  request_body(content = RestartStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn restart_stack() {}

/// Restarts the target stack. `docker compose restart`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct RestartStack {
  /// Id or name
  pub stack: String,
  /// Filter to only restart specific services.
  /// If empty, will restart all services.
  #[serde(default)]
  pub services: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/PauseStack",
  description = "Pauses the target stack.",
  request_body(content = PauseStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn pause_stack() {}

/// Pauses the target stack. `docker compose pause`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct PauseStack {
  /// Id or name
  pub stack: String,
  /// Filter to only pause specific services.
  /// If empty, will pause all services.
  #[serde(default)]
  pub services: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/UnpauseStack",
  description = "Unpauses the target stack.",
  request_body(content = UnpauseStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn unpause_stack() {}

/// Unpauses the target stack. `docker compose unpause`. Response: [Update].
///
/// Note. This is the only way to restart a paused container.
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct UnpauseStack {
  /// Id or name
  pub stack: String,
  /// Filter to only unpause specific services.
  /// If empty, will unpause all services.
  #[serde(default)]
  pub services: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/StopStack",
  description = "Stops the target stack.",
  request_body(content = StopStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn stop_stack() {}

/// Stops the target stack. `docker compose stop`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct StopStack {
  /// Id or name
  pub stack: String,
  /// Override the default termination max time.
  pub stop_time: Option<i32>,
  /// Filter to only stop specific services.
  /// If empty, will stop all services.
  #[serde(default)]
  pub services: Vec<String>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/DestroyStack",
  description = "Destroys the target stack.",
  request_body(content = DestroyStack),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn destroy_stack() {}

/// Destoys the target stack. `docker compose down`. Response: [Update]
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct DestroyStack {
  /// Id or name
  pub stack: String,
  /// Filter to only destroy specific services.
  /// If empty, will destroy all services.
  #[serde(default)]
  pub services: Vec<String>,
  /// Pass `--remove-orphans`
  #[serde(default)]
  pub remove_orphans: bool,
  /// Override the default termination max time.
  pub stop_time: Option<i32>,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/RunStackService",
  description = "Runs a one-time command against a service using docker compose run. Requires Execute on the Stack and Terminal permission.",
  request_body(content = RunStackService),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn run_stack_service() {}

/// Runs a one-time command against a service using `docker compose run`.
/// Requires Execute on the Stack and Terminal permission.
/// Response: [Update]
#[typeshare]
#[derive(Clone, PartialEq, Serialize, Deserialize, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct RunStackService {
  /// Id or name
  pub stack: String,
  /// Service to run
  pub service: String,
  /// Command and args to pass to the service container
  pub command: Option<Vec<String>>,
  /// Do not allocate TTY
  pub no_tty: Option<bool>,
  /// Do not start linked services
  pub no_deps: Option<bool>,
  /// Detach container on run
  pub detach: Option<bool>,
  /// Map service ports to the host
  pub service_ports: Option<bool>,
  /// Extra environment variables for the run
  pub env: Option<HashMap<String, String>>,
  /// Working directory inside the container
  pub workdir: Option<String>,
  /// User to run as inside the container
  pub user: Option<String>,
  /// Override the default entrypoint
  pub entrypoint: Option<String>,
  /// Pull the image before running
  pub pull: Option<bool>,
}

/// Shows the `env` keys only: the values may be secrets, and the
/// request is recorded in tracing spans and logs (eg. as a stage of
/// a Procedure).
impl std::fmt::Debug for RunStackService {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let RunStackService {
      stack,
      service,
      command,
      no_tty,
      no_deps,
      detach,
      service_ports,
      env,
      workdir,
      user,
      entrypoint,
      pull,
    } = self;
    let env_keys = env.as_ref().map(|env| {
      let mut keys = env.keys().collect::<Vec<_>>();
      keys.sort();
      keys
    });
    f.debug_struct("RunStackService")
      .field("stack", stack)
      .field("service", service)
      .field("command", command)
      .field("no_tty", no_tty)
      .field("no_deps", no_deps)
      .field("detach", detach)
      .field("service_ports", service_ports)
      .field("env (keys)", &env_keys)
      .field("workdir", workdir)
      .field("user", user)
      .field("entrypoint", entrypoint)
      .field("pull", pull)
      .finish()
  }
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/BatchDestroyStack",
  description = "Destroys multiple Stacks in parallel that match pattern.",
  request_body(content = BatchDestroyStack),
  responses(
    (status = 200, description = "The batch execution response", body = [super::BatchExecutionResponseItem]),
  ),
)]
pub fn batch_destroy_stack() {}

/// Destroys multiple Stacks in parallel that match pattern. Response: [BatchExecutionResponse].
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(BatchExecutionResponse)]
#[error(mogh_error::Error)]
pub struct BatchDestroyStack {
  /// Id or name or wildcard pattern or regex.
  /// Supports multiline and comma delineated combinations of the above.
  ///
  /// Example:
  /// ```text
  /// # match all foo-* stacks
  /// foo-*
  /// # add some more
  /// extra-stack-1, extra-stack-2
  /// ```
  pub pattern: String,

  /// Filter matches by tag.
  /// If empty, skips tag filtering.
  #[serde(default)]
  pub tags: Vec<String>,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn run_stack_service_debug_leaves_out_env_values() {
    let request: RunStackService =
      serde_json::from_value(serde_json::json!({
        "stack": "app",
        "service": "migrate",
        "env": { "DB_PASSWORD": "s3cret" }
      }))
      .unwrap();
    // Also as a Procedure stage.
    for debug in [
      format!("{request:?}"),
      format!(
        "{:?}",
        super::super::Execution::RunStackService(request)
      ),
    ] {
      assert!(debug.contains("DB_PASSWORD"), "{debug}");
      assert!(!debug.contains("s3cret"), "{debug}");
    }
  }
}
