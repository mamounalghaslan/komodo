use anyhow::Context;
use komodo_client::{
  api::read::{
    ListDiskScanHistory, ListDiskScanHistoryResponse,
    ListLatestDiskScans, ListLatestDiskScansResponse,
  },
  entities::{permission::PermissionLevel, server::Server},
};
use mogh_resolver::Resolve;

use crate::{
  disk::store,
  permission::{get_check_permissions, list_resource_ids_for_user},
  resource,
};

use super::ReadArgs;

impl Resolve<ReadArgs> for ListLatestDiskScans {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListLatestDiskScansResponse> {
    let servers = resource::list_full_for_user::<Server>(
      Default::default(),
      None,
      None,
      user,
      PermissionLevel::Read.into(),
      &[],
    )
    .await
    .context("Failed to query the servers")?;
    Ok(
      store::list_latest(
        servers.into_iter().map(|server| (server.id, server.name)),
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListDiskScanHistory {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListDiskScanHistoryResponse> {
    let read = PermissionLevel::Read.into();
    let server_ids = match self.server {
      Some(server) => Some(vec![
        get_check_permissions::<Server>(&server, user, read)
          .await?
          .id,
      ]),
      None => {
        list_resource_ids_for_user::<Server>(None, user, read).await?
      }
    };
    Ok(store::history(server_ids).await?)
  }
}
