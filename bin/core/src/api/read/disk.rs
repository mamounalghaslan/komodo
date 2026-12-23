use anyhow::Context;
use komodo_client::{
  api::read::{
    ListDiskScanHistory, ListDiskScanHistoryResponse,
    ListDiskScanSummaries, ListDiskScanSummariesResponse,
    ListLatestDiskScans, ListLatestDiskScansResponse,
  },
  entities::server::Server,
};
use mogh_resolver::Resolve;

use crate::{disk::store, resource};

use super::ReadArgs;

/// The id and name of each server.
async fn servers()
-> anyhow::Result<impl Iterator<Item = (String, String)>> {
  let servers =
    resource::list_all_resources::<Server>(None, None, None)
      .await
      .context("Failed to query the servers")?;
  Ok(servers.into_iter().map(|server| (server.id, server.name)))
}

impl Resolve<ReadArgs> for ListLatestDiskScans {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListLatestDiskScansResponse> {
    Ok(store::list_latest(servers().await?).await?)
  }
}

impl Resolve<ReadArgs> for ListDiskScanSummaries {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListDiskScanSummariesResponse> {
    let ids = servers().await?.map(|(id, _)| id);
    Ok(store::list_summaries(ids).await?)
  }
}

impl Resolve<ReadArgs> for ListDiskScanHistory {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListDiskScanHistoryResponse> {
    let server_ids = match self.server {
      Some(server) => {
        Some(vec![resource::get::<Server>(&server).await?.id])
      }
      None => None,
    };
    Ok(store::history(server_ids).await?)
  }
}
