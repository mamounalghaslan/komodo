//! What an execution is about, looked up before it runs: its
//! [Operation] and [ResourceTarget], and the in progress Update made
//! for it.

use komodo_client::entities::{
  Operation, ResourceTarget, alerter::Alerter, server::Server,
  update::Update, user::User,
};

use crate::{
  helpers::update::{add_update_without_send, make_update},
  resource,
};

use super::ExecuteRequest;

pub async fn init_execution_update(
  request: &ExecuteRequest,
  user: &User,
) -> anyhow::Result<Update> {
  let target = execution_target(request).await?;
  create_execution_update(target, user).await
}

/// The [Operation] and [ResourceTarget] of an execution.
///
/// Fails when the target doesn't exist. Looked up before the
/// execution's Update is created: this answers the caller of
/// `/execute` with a `404`, and leaves no failed Update behind.
pub async fn execution_target(
  request: &ExecuteRequest,
) -> anyhow::Result<(Operation, ResourceTarget)> {
  let server = async |server: &str| {
    let id = resource::get::<Server>(server).await?.id;
    anyhow::Ok(ResourceTarget::Server(id))
  };
  Ok(match request {
    ExecuteRequest::ScanDisk(data) => {
      (Operation::ScanDisk, server(&data.server).await?)
    }
    ExecuteRequest::CleanDisk(data) => {
      (Operation::CleanDisk, server(&data.server).await?)
    }
    ExecuteRequest::TestAlerter(data) => {
      let id = resource::get::<Alerter>(&data.alerter).await?.id;
      (Operation::TestAlerter, ResourceTarget::Alerter(id))
    }
    ExecuteRequest::BackupCoreDatabase(_) => {
      (Operation::BackupCoreDatabase, ResourceTarget::system())
    }
    ExecuteRequest::RotateAllServerKeys(_) => {
      (Operation::RotateAllServerKeys, ResourceTarget::system())
    }
    ExecuteRequest::RotateCoreKeys(_) => {
      (Operation::RotateCoreKeys, ResourceTarget::system())
    }
  })
}

/// Creates the in progress Update of an execution, for the target
/// from [execution_target].
pub async fn create_execution_update(
  (operation, target): (Operation, ResourceTarget),
  user: &User,
) -> anyhow::Result<Update> {
  let mut update = make_update(target, operation, user);
  update.in_progress();

  // Don't actually send it here, let the handlers send it after they can set action state.
  update.id = add_update_without_send(&update).await?;

  Ok(update)
}
