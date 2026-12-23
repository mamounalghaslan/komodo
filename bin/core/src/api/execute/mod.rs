use std::pin::Pin;

use anyhow::Context;
use axum::{Extension, Router, extract::Path, routing::post};
use axum_extra::{TypedHeader, headers::ContentType};
use formatting::format_serror;
use futures_util::future::join_all;
use komodo_client::{
  api::execute::*,
  entities::{
    Operation,
    permission::PermissionLevel,
    resource::ResourceQuery,
    update::{Log, Update},
    user::User,
  },
};
use mogh_error::JsonString;
use mogh_error::StatusCode;
use mogh_error::{Json, Variant};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumDiscriminants};
use typeshare::typeshare;
use uuid::Uuid;

use crate::{
  auth::authenticated,
  helpers::mask::SecretMasker,
  helpers::{
    cancel::CancelRefusal,
    query::get_all_tags,
    status::marked_status,
    update::{
      find_update, handle_resolve_result, mask_secrets,
      push_masked_error_log, update_update,
    },
  },
  resource::{KomodoResource, list_full_for_user_using_pattern},
};

mod alerter;
mod build;
mod disk;
mod maintenance;
mod repo;
mod server;
mod target;

use disk::DiskWork;

pub use target::{
  check_execution_target, create_execution_update,
  init_execution_update,
};

/// The logs a Periphery response gives an Update.
trait IntoLogs {
  fn into_logs(self) -> Vec<Log>;
}

impl IntoLogs for Log {
  fn into_logs(self) -> Vec<Log> {
    vec![self]
  }
}

impl IntoLogs for Vec<Log> {
  fn into_logs(self) -> Vec<Log> {
    self
  }
}

pub struct ExecuteArgs {
  /// The task id.
  /// Unique for every '/execute' call.
  pub task_id: Uuid,
  pub user: User,
  pub update: Update,
}

#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, Resolve, EnumDiscriminants,
)]
#[strum_discriminants(
  name(ExecuteRequestMethod),
  derive(Display, Deserialize)
)]
#[args(ExecuteArgs)]
#[response(JsonString)]
#[error(mogh_error::Error)]
#[serde(tag = "type", content = "params")]
pub enum ExecuteRequest {
  // ==== BUILD ====
  RunBuild(RunBuild),
  BatchRunBuild(BatchRunBuild),
  CancelBuild(CancelBuild),

  // ==== REPO ====
  CloneRepo(CloneRepo),
  BatchCloneRepo(BatchCloneRepo),
  PullRepo(PullRepo),
  BatchPullRepo(BatchPullRepo),
  BuildRepo(BuildRepo),
  BatchBuildRepo(BatchBuildRepo),
  CancelRepoBuild(CancelRepoBuild),

  // ==== ALERTER ====
  TestAlerter(TestAlerter),
  SendAlert(SendAlert),

  // ==== SERVER ====
  StartContainer(StartContainer),
  RestartContainer(RestartContainer),
  PauseContainer(PauseContainer),
  UnpauseContainer(UnpauseContainer),
  StopContainer(StopContainer),
  DestroyContainer(DestroyContainer),
  StartAllContainers(StartAllContainers),
  RestartAllContainers(RestartAllContainers),
  PauseAllContainers(PauseAllContainers),
  UnpauseAllContainers(UnpauseAllContainers),
  StopAllContainers(StopAllContainers),
  PruneContainers(PruneContainers),
  DeleteNetwork(DeleteNetwork),
  PruneNetworks(PruneNetworks),
  DeleteImage(DeleteImage),
  PruneImages(PruneImages),
  DeleteVolume(DeleteVolume),
  PruneVolumes(PruneVolumes),
  PruneDockerBuilders(PruneDockerBuilders),
  PruneBuildx(PruneBuildx),
  PruneSystem(PruneSystem),

  // ==== DISK ====
  ScanDisk(ScanDisk),
  CleanDisk(CleanDisk),

  // ==== MAINTENANCE ====
  ClearRepoCache(ClearRepoCache),
  BackupCoreDatabase(BackupCoreDatabase),
  RotateAllServerKeys(RotateAllServerKeys),
  RotateCoreKeys(RotateCoreKeys),
  RotateEncryptionKey(RotateEncryptionKey),
}

pub fn router() -> Router {
  authenticated::<true>(
    Router::new()
      .route("/", post(handler))
      .route("/{variant}", post(variant_handler)),
  )
}

async fn variant_handler(
  user: Extension<User>,
  Path(Variant { variant }): Path<Variant>,
  Json(params): Json<serde_json::Value>,
) -> mogh_error::Result<(TypedHeader<ContentType>, String)> {
  // An unknown method (or alias of one) or params which don't
  // parse: 422, naming the field, never a value of the params.
  let req: ExecuteRequest =
    mogh_error::variant_request(&variant, params)?;
  handler(user, Json(req)).await
}

async fn handler(
  Extension(user): Extension<User>,
  Json(request): Json<ExecuteRequest>,
) -> mogh_error::Result<(TypedHeader<ContentType>, String)> {
  let res = match inner_handler(request, user)
    .await
    .map_err(execute_error)?
  {
    ExecutionResult::Single(update) => serde_json::to_string(&update)
      .context("Failed to serialize Update")?,
    ExecutionResult::Batch(res) => res,
  };
  Ok((TypedHeader(ContentType::json()), res))
}

/// The status of a refused execution: the [marked_status] markers,
/// and `409` for a cancel with nothing to cancel ([CancelRefusal]).
fn execute_error(e: anyhow::Error) -> mogh_error::Error {
  let cancel_refused = e.downcast_ref::<CancelRefusal>().is_some();
  let mut e = marked_status(e.into());
  if cancel_refused && e.status == StatusCode::INTERNAL_SERVER_ERROR {
    e.status = StatusCode::CONFLICT;
  }
  e
}

#[typeshare(serialized_as = "Update")]
type BoxUpdate = Box<Update>;

pub enum ExecutionResult {
  Single(BoxUpdate),
  /// The batch contents will be pre serialized here
  Batch(String),
}

pub fn inner_handler(
  request: ExecuteRequest,
  user: User,
) -> Pin<
  Box<
    dyn std::future::Future<Output = anyhow::Result<ExecutionResult>>
      + Send,
  >,
> {
  Box::pin(async move {
    let task_id = Uuid::new_v4();

    // Refuse the user before looking into, or recording, anything.
    let target = check_execution_target(&request, &user).await?;

    // What the request itself makes impossible is refused before its
    // Update is stored, so the caller gets the 4xx.
    validate_request(&request, &user).await?;

    // Need to validate no cancel is active before any update is created.
    // This ensures no double update created if Cancel is called more than once for the same request.
    build::validate_cancel_build(&request).await?;
    repo::validate_cancel_repo_build(&request).await?;

    // Last, as it keeps the Server from here on. Given back when it is
    // dropped, also when anything below fails.
    let disk_work = disk::reserve(&request).await?;

    let update = create_execution_update(target, &user).await?;

    // This will be the case for the Batch exections,
    // they don't have their own updates.
    // The batch calls also call "inner_handler" themselves,
    // and in their case will spawn tasks, so that isn't necessary
    // here either.
    if update.operation == Operation::None {
      return Ok(ExecutionResult::Batch(
        task(task_id, request, user, update, disk_work).await?,
      ));
    }

    spawn_execution_task(
      task_id,
      update.id.clone(),
      task(task_id, request, user, update.clone(), disk_work),
    );

    Ok(ExecutionResult::Single(update.into()))
  })
}

/// Spawns the task of an execution whose Update was created, which
/// continues running after the caller returns, and another task
/// which watches it: an error or a panic of the execution task is
/// logged to the Update, which is finalized (the execution task
/// can't do that itself, it errored out).
fn spawn_execution_task<T: Send + 'static>(
  task_id: Uuid,
  update_id: String,
  execution: impl Future<Output = anyhow::Result<T>> + Send + 'static,
) {
  let handle = tokio::spawn(execution);
  tokio::spawn(async move {
    let (warning, stage, error) = match handle.await {
      Ok(Err(e)) => (
        format!("/execute request task error: {e:#}"),
        "Task Error",
        format_serror(&e.into()),
      ),
      Err(e) => (
        format!("/execute request spawn error: {e:?}"),
        "Spawn Error",
        format!("{e:#?}"),
      ),
      _ => return,
    };
    // The error can quote secret values,
    // see [push_masked_error_log].
    let masker = SecretMasker::load().await;
    warn!(
      api = "Execute",
      task_id = task_id.to_string(),
      "{}",
      mask_secrets(&masker, &warning),
    );
    let res = async {
      // Nothing to do if update was never actually created,
      // which is the case when the id is empty.
      if update_id.is_empty() {
        return Ok(());
      }
      let mut update = find_update(&update_id)
        .await
        .context("Failed to query to db")?
        .context("No Update exists with given id")?;
      push_masked_error_log(&mut update, &masker, stage, error);
      update.finalize();
      update_update(update).await
    }
    .await;

    if let Err(e) = res {
      warn!(
        api = "Execute",
        task_id = task_id.to_string(),
        update_id,
        "Failed to modify Update with task error log | {e:#}"
      );
    }
  });
}

async fn task(
  id: Uuid,
  request: ExecuteRequest,
  user: User,
  update: Update,
  disk_work: Option<DiskWork>,
) -> anyhow::Result<String> {
  let method: ExecuteRequestMethod = (&request).into();

  let user_id = user.id.clone();
  let username = user.username.clone();

  info!(
    api = "Execute",
    task_id = id.to_string(),
    method = method.to_string(),
    user_id,
    username,
    "EXECUTE REQUEST",
  );

  let res = if let Some(work) = disk_work {
    work.run(update).await.and_then(|update| {
      serde_json::to_string(&update)
        .context("failed to serialize response")
    })
  } else {
    match request
      .resolve(&ExecuteArgs {
        user,
        update,
        task_id: id,
      })
      .await
    {
      Err(e) => Err(e.error),
      Ok(JsonString::Err(e)) => Err(
        anyhow::Error::from(e)
          .context("failed to serialize response"),
      ),
      Ok(JsonString::Ok(res)) => Ok(res),
    }
  };

  if let Err(e) = &res {
    // The error can quote secret values,
    // see [push_masked_error_log].
    let error =
      mask_secrets(&SecretMasker::load().await, &format!("{e:#}"));
    warn!(
      api = "Execute",
      task_id = id.to_string(),
      method = method.to_string(),
      user_id,
      username,
      "EXECUTE REQUEST | ERROR: {error}"
    );
  }

  res
}

/// Runs an execution inline as `user`, outside the `/execute`
/// handler: creates its Update (checking `user` may run it, see
/// [init_execution_update]), resolves it, and finalizes the Update
/// with the error should the execution return one, as the handler's
/// monitor (which doesn't watch inline runs) does, so it is never
/// left In Progress. `wrap` is the request's [ExecuteRequest]
/// variant, eg. `run_inline(scan, ExecuteRequest::ScanDisk, user)`.
/// Returns the finished Update, a failed one included: Err only when
/// no Update could be made, or the failed one not be finalized.
pub async fn run_inline<R>(
  request: R,
  wrap: fn(R) -> ExecuteRequest,
  user: &User,
) -> anyhow::Result<Update>
where
  R: Resolve<ExecuteArgs, Response = Update, Error = mogh_error::Error>
    + Clone,
{
  let update =
    init_execution_update(&wrap(request.clone()), user).await?;
  let update_id = update.id.clone();
  let res = request
    .resolve(&ExecuteArgs {
      user: user.clone(),
      update,
      task_id: Uuid::new_v4(),
    })
    .await
    .map_err(|e| e.error);
  handle_resolve_result(res, &update_id).await
}

/// Refuses what the request itself makes impossible. Run before the
/// execution's Update is stored ([inner_handler], and
/// [init_execution_update] for the inline runs): a refusal from
/// inside the resolver only fails the Update the caller already has,
/// so its status never reaches the caller. The resolvers keep their
/// own checks. Covers SendAlert without an Alerter to send to (`403` /
/// `400`).
pub async fn validate_request(
  request: &ExecuteRequest,
  user: &User,
) -> anyhow::Result<()> {
  if let ExecuteRequest::SendAlert(request) = request {
    alerter::send_alert_targets(request, user).await?;
  }
  Ok(())
}

/// A batch execution: the single execution it runs on each resource
/// its `pattern` / `tags` match.
trait BatchExecute {
  type Resource: KomodoResource;
  /// The single execution's request.
  type Single;
  /// The [ExecuteRequest] variant of [Self::Single].
  const REQUEST: fn(Self::Single) -> ExecuteRequest;
  /// The single execution on the resource `name`. Takes `&self` so
  /// the batch request can pass any per run overrides down.
  fn single(&self, name: String) -> Self::Single;
}

/// The names of the resources of type `R` a batch matches by
/// `pattern` and `tags`, among those `user` has `level` on.
async fn batch_targets<R: KomodoResource>(
  pattern: &str,
  tags: &[String],
  user: &User,
  level: PermissionLevel,
) -> anyhow::Result<Vec<String>> {
  let all_tags = if tags.is_empty() {
    vec![]
  } else {
    get_all_tags(None).await?
  };
  let resources = list_full_for_user_using_pattern::<R>(
    pattern,
    ResourceQuery {
      tags: tags.to_vec(),
      ..Default::default()
    },
    None,
    None,
    user,
    level.into(),
    &all_tags,
  )
  .await?;
  Ok(
    resources
      .into_iter()
      .map(|resource| resource.name)
      .collect(),
  )
}

#[instrument("BatchExecute", skip(batch, user))]
async fn batch_execute<E: BatchExecute>(
  batch: &E,
  pattern: &str,
  tags: &[String],
  user: &User,
) -> anyhow::Result<BatchExecutionResponse> {
  let names = batch_targets::<E::Resource>(
    pattern,
    tags,
    user,
    PermissionLevel::Execute,
  )
  .await?;

  let futures = names.into_iter().map(|name| {
    let user = user.clone();
    let request = E::REQUEST(batch.single(name.clone()));
    async move {
      inner_handler(request, user)
        .await
        .map(|r| {
          let ExecutionResult::Single(update) = r else {
            unreachable!()
          };
          update
        })
        .map_err(|e| BatchExecutionResponseItemErr {
          name,
          error: e.into(),
        })
        .into()
    }
  });
  Ok(join_all(futures).await)
}

#[cfg(test)]
mod tests {
  use anyhow::anyhow;
  use serde_json::json;

  use crate::helpers::status::bad_request;

  use super::*;

  async fn variant_error(
    variant: &str,
    params: serde_json::Value,
  ) -> mogh_error::Error {
    variant_handler(
      Extension(User::default()),
      Path(Variant {
        variant: variant.to_string(),
      }),
      Json(params),
    )
    .await
    .unwrap_err()
  }

  #[test]
  fn refused_cancels_are_409() {
    let e =
      anyhow::Error::new(CancelRefusal::AlreadyCancelled("Build"))
        .context("Failed to validate cancel");
    assert_eq!(execute_error(e).status, StatusCode::CONFLICT);
    let e = bad_request("Nothing to send the alert to");
    assert_eq!(execute_error(e).status, StatusCode::BAD_REQUEST);
    let e = anyhow!("database down");
    assert_eq!(
      execute_error(e).status,
      StatusCode::INTERNAL_SERVER_ERROR
    );
  }

  /// Each batch type runs its single execution on the matched
  /// resource.
  #[test]
  fn batches_run_the_single_request_on_each_target() {
    fn single<E>(batch: serde_json::Value)
    where
      E: BatchExecute + serde::de::DeserializeOwned,
    {
      let batch: E = serde_json::from_value(batch).unwrap();
      let single = batch.single(String::from("target"));
      let request = serde_json::to_value(E::REQUEST(single)).unwrap();
      // The single request targets the matched resource.
      assert!(
        request["params"]
          .as_object()
          .unwrap()
          .values()
          .any(|value| value == "target"),
        "{request}"
      );
    }
    let plain = json!({ "pattern": "*", "tags": ["prod"] });
    single::<BatchRunBuild>(plain.clone());
    single::<BatchCloneRepo>(plain.clone());
    single::<BatchPullRepo>(plain.clone());
    single::<BatchBuildRepo>(plain);
  }

  /// An unknown method and params which don't parse are both the
  /// caller's error, 422 (mogh_error::variant_request): it was
  /// 404 / 400 here.
  #[tokio::test]
  async fn malformed_requests_are_422() {
    let e = variant_error("RunNothing", json!({})).await;
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let e = variant_error("RunBuild", json!({})).await;
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
  }
}
