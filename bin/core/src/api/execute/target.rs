//! What an execution is about, checked before it runs: its
//! [Operation] and [ResourceTarget], the permission the user needs on
//! it, and the in progress Update made for it.

use komodo_client::entities::{
  Operation, ResourceTarget, alerter::Alerter,
  permission::PermissionLevel, server::Server, update::Update,
  user::User,
};

use crate::{
  helpers::{
    status::forbidden,
    update::{add_update_without_send, make_update},
  },
  permission::get_check_permissions,
};

use super::ExecuteRequest;

pub async fn init_execution_update(
  request: &ExecuteRequest,
  user: &User,
) -> anyhow::Result<Update> {
  let target = check_execution_target(request, user).await?;
  create_execution_update(target, user).await
}

/// The [Operation] and [ResourceTarget] of an execution.
///
/// Checks the user may run it: `Execute` on the target resource, or
/// admin for the maintenance executions. The execution checks this
/// itself too, but only after its Update is created, and the caller
/// of `/execute` only ever sees that Update. Checking first answers
/// the caller with `403` and leaves no failed Update behind.
pub async fn check_execution_target(
  request: &ExecuteRequest,
  user: &User,
) -> anyhow::Result<(Operation, ResourceTarget)> {
  macro_rules! init_execution_match {
    (
      resource: [$(($Variant:ident, $ResType:ident, $field:ident)),* $(,)?],
      admin: [$($AdminVariant:ident),* $(,)?],
    ) => {
      match &request {
        $(
          ExecuteRequest::$Variant(data) => (
            Operation::$Variant,
            ResourceTarget::$ResType(
              get_check_permissions::<$ResType>(
                &data.$field,
                user,
                PermissionLevel::Execute.into(),
              )
              .await?
              .id,
            ),
          ),
        )*
        $(
          ExecuteRequest::$AdminVariant(_data) => {
            if !user.admin {
              return Err(forbidden("This method is admin only."));
            }
            (Operation::$AdminVariant, ResourceTarget::system())
          }
        )*
      }
    };
  }

  let target = init_execution_match!(
    resource: [
      // Server
      (ScanDisk, Server, server),
      (CleanDisk, Server, server),
      // Alerter
      (TestAlerter, Alerter, alerter),
    ],
    admin: [
      BackupCoreDatabase,
      RotateAllServerKeys,
      RotateCoreKeys,
    ],
  );

  Ok(target)
}

/// Creates the in progress Update of an execution checked with
/// [check_execution_target].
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
