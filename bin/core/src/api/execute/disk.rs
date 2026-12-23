//! The disk scan and cleanup of a Server, see [crate::disk].

use komodo_client::{
  api::execute::{CleanDisk, ScanDisk},
  entities::{
    permission::PermissionLevel, server::Server, update::Update,
  },
};
use mogh_resolver::Resolve;
use uuid::Uuid;

use crate::{
  disk,
  helpers::{status::bad_request, update::update_update},
  monitor::refresh_server_cache,
  permission::get_check_permissions,
  resource,
  state::action_states,
};

use super::ExecuteArgs;

/// Refuses a scan before its Update is stored.
pub async fn validate_scan(request: &ScanDisk) -> anyhow::Result<()> {
  if Uuid::parse_str(&request.run_id).is_err() {
    return Err(bad_request(
      "The 'run_id' of a scan must be a UUID.",
    ));
  }
  let server = resource::get::<Server>(&request.server).await?;
  disk::check_idle(&server).await
}

/// Refuses a cleanup before its Update is stored.
pub async fn validate_cleanup(
  request: &CleanDisk,
) -> anyhow::Result<()> {
  let server = resource::get::<Server>(&request.server).await?;
  disk::check_idle(&server).await?;
  disk::select(&server, &request.scan_id, &request.items).await?;
  Ok(())
}

impl Resolve<ExecuteArgs> for ScanDisk {
  #[instrument(
    "ScanDisk",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      server = self.server,
      run_id = self.run_id,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;
    let state = action_states()
      .server
      .get_or_insert_default(&server.id)
      .await;
    // Container operations may run meanwhile, and keep their counts.
    let guard = state.update_custom(
      |state| state.scanning_disk = true,
      |state| state.scanning_disk = false,
      true,
    )?;
    let mut update = update.clone();
    // Sent after setting the action state, which the UI reads then.
    update_update(update.clone()).await?;

    disk::scan(&server, self.run_id, &mut update).await;

    update.finalize();
    drop(guard);
    update_update(update.clone()).await?;
    Ok(update)
  }
}

impl Resolve<ExecuteArgs> for CleanDisk {
  #[instrument(
    "CleanDisk",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      server = self.server,
      scan_id = self.scan_id,
      items = self.items.len(),
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;
    let state = action_states()
      .server
      .get_or_insert_default(&server.id)
      .await;
    // Container operations may run meanwhile, and keep their counts.
    let guard = state.update_custom(
      |state| state.cleaning_disk = true,
      |state| state.cleaning_disk = false,
      true,
    )?;
    // Again, as a scan or cleanup may have ended since the request was
    // validated. From here on none can start.
    let (scan, selected) =
      disk::select(&server, &self.scan_id, &self.items).await?;
    let mut update = update.clone();
    // Sent after setting the action state, which the UI reads then.
    update_update(update.clone()).await?;

    disk::clean(&server, &scan, &selected, &mut update).await;

    // For the lists of containers, images and volumes.
    refresh_server_cache(&server, true).await;
    update.finalize();
    drop(guard);
    update_update(update.clone()).await?;
    Ok(update)
  }
}
