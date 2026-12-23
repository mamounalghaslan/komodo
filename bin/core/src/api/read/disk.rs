use anyhow::Context;
use komodo_client::{
  api::read::{
    ListDiskScanHistory, ListDiskScanHistoryResponse,
    ListDiskScanSummaries, ListDiskScanSummariesResponse,
    ListLatestDiskScans, ListLatestDiskScansResponse,
  },
  entities::{
    permission::PermissionLevel, server::Server, user::User,
  },
};
use mogh_resolver::Resolve;

use crate::{
  disk::store,
  permission::{get_check_permissions, list_resource_ids_for_user},
  resource,
};

use super::ReadArgs;

/// The id and name of each server the user can read.
async fn readable_servers(
  user: &User,
) -> anyhow::Result<impl Iterator<Item = (String, String)>> {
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
  Ok(servers.into_iter().map(|server| (server.id, server.name)))
}

impl Resolve<ReadArgs> for ListLatestDiskScans {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListLatestDiskScansResponse> {
    Ok(store::list_latest(readable_servers(user).await?).await?)
  }
}

impl Resolve<ReadArgs> for ListDiskScanSummaries {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListDiskScanSummariesResponse> {
    Ok(store::list_summaries(readable_servers(user).await?).await?)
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
