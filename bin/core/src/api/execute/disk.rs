//! The disk scan and cleanup of a Server, see [crate::disk].

use komodo_client::{
  api::execute::{CleanDisk, ScanDisk},
  entities::{disk_scan::DiskScan, server::Server, update::Update},
};
use mogh_resolver::Resolve;
use uuid::Uuid;

use crate::{
  disk::{self, Reservation},
  helpers::{status::bad_request, update::update_update},
  monitor::refresh_server_cache,
  resource,
};

use super::{ExecuteArgs, ExecuteRequest};

/// A scan or cleanup which was checked and has its Server reserved.
pub struct DiskWork {
  server: Server,
  reservation: Reservation,
  kind: Kind,
}

enum Kind {
  Scan {
    run_id: String,
  },
  Cleanup {
    scan: DiskScan,
    /// The places of the items in the scan's list.
    selected: Vec<usize>,
  },
}

/// Checks a disk scan or cleanup and reserves its Server, before its
/// Update is stored: of two at the same time, the second is refused
/// and leaves no failed Update. None for any other request.
pub async fn reserve(
  request: &ExecuteRequest,
) -> anyhow::Result<Option<DiskWork>> {
  match request {
    ExecuteRequest::ScanDisk(request) => {
      let server = resource::get::<Server>(&request.server).await?;
      reserve_scan(server, request).await.map(Some)
    }
    ExecuteRequest::CleanDisk(request) => {
      let server = resource::get::<Server>(&request.server).await?;
      reserve_cleanup(server, request).await.map(Some)
    }
    _ => Ok(None),
  }
}

async fn reserve_scan(
  server: Server,
  request: &ScanDisk,
) -> anyhow::Result<DiskWork> {
  if Uuid::parse_str(&request.run_id).is_err() {
    return Err(bad_request(
      "The 'run_id' of a scan must be a UUID.",
    ));
  }
  let reservation = disk::reserve_for_scan(&server).await?;
  Ok(DiskWork {
    server: read_again(&server).await?,
    reservation,
    kind: Kind::Scan {
      run_id: request.run_id.clone(),
    },
  })
}

async fn reserve_cleanup(
  server: Server,
  request: &CleanDisk,
) -> anyhow::Result<DiskWork> {
  // Reserved first: from then on no other scan or cleanup changes
  // what is selected from.
  let reservation = disk::reserve_for_cleanup(&server).await?;
  let server = read_again(&server).await?;
  let (scan, selected) =
    disk::select(&server, &request.scan_id, &request.items).await?;
  Ok(DiskWork {
    server,
    reservation,
    kind: Kind::Cleanup { scan, selected },
  })
}

/// Once it is reserved: a rotation of its keys may have ended just
/// before that. With the old key, a request takes the new connection
/// for a stale one and ends it.
async fn read_again(server: &Server) -> anyhow::Result<Server> {
  resource::get::<Server>(&server.id).await
}

impl DiskWork {
  #[instrument(
    "DiskWork",
    skip_all,
    fields(
      operator = update.operator,
      update_id = update.id,
      server = self.server.id,
      run_id,
      scan_id,
      items,
    )
  )]
  pub async fn run(
    self,
    mut update: Update,
  ) -> anyhow::Result<Update> {
    let DiskWork {
      server,
      reservation,
      kind,
    } = self;
    let span = tracing::Span::current();
    match &kind {
      Kind::Scan { run_id } => {
        span.record("run_id", run_id);
      }
      Kind::Cleanup { scan, selected } => {
        span.record("scan_id", &scan.id);
        span.record("items", selected.len());
      }
    }
    // Sent while the Server is reserved, as the UI reads its action
    // state then.
    update_update(update.clone()).await?;
    match kind {
      Kind::Scan { run_id } => {
        disk::scan(&server, run_id, &mut update).await;
      }
      Kind::Cleanup { scan, selected } => {
        disk::clean(&server, &scan, &selected, &mut update).await;
        // For the lists of containers, images and volumes.
        refresh_server_cache(&server, true).await;
      }
    }
    update.finalize();
    drop(reservation);
    update_update(update.clone()).await?;
    Ok(update)
  }
}

// `/execute` reserves before the Update is stored and runs the
// [DiskWork] itself. These are for a run from inside Core.

impl Resolve<ExecuteArgs> for ScanDisk {
  async fn resolve(
    self,
    ExecuteArgs { update, .. }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let server = resource::get::<Server>(&self.server).await?;
    let work = reserve_scan(server, &self).await?;
    Ok(work.run(update.clone()).await?)
  }
}

impl Resolve<ExecuteArgs> for CleanDisk {
  async fn resolve(
    self,
    ExecuteArgs { update, .. }: &ExecuteArgs,
  ) -> mogh_error::Result<Update> {
    let server = resource::get::<Server>(&self.server).await?;
    let work = reserve_cleanup(server, &self).await?;
    Ok(work.run(update.clone()).await?)
  }
}

#[cfg(test)]
mod tests {
  use database::mungos::mongodb::bson::oid::ObjectId;
  use komodo_client::{
    api::execute::CleanDiskItem, entities::disk_scan::DiskItemKind,
  };
  use serde_json::json;

  use crate::state::init_test_db_client;

  use super::*;

  /// A key rotation can end between reading the server and reserving
  /// it. The server as it was before has the old key.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn the_server_is_read_after_it_is_reserved() {
    crate::encryption::init_test_keys();
    let db = init_test_db_client("disk_reserved_server").await;
    let before = Server {
      id: ObjectId::new().to_hex(),
      name: String::from("web-1"),
      ..Default::default()
    };
    let mut now = before.clone();
    now.info.public_key = String::from("the new key");
    db.servers.insert_one(&now).await.unwrap();

    let scan = ScanDisk {
      server: now.id.clone(),
      run_id: Uuid::new_v4().to_string(),
    };
    let work = reserve_scan(before.clone(), &scan).await.unwrap();
    assert_eq!(work.server.info.public_key, "the new key");
    drop(work);

    let item = json!({
      "kind": "Volume", "id": "data", "name": "data", "tags": [],
      "count": 1, "bytes": 1, "blocked_by": [], "origin": "Unknown",
    });
    let stored = DiskScan {
      id: ObjectId::new().to_hex(),
      server_id: now.id.clone(),
      items: vec![serde_json::from_value(item).unwrap()],
      ..Default::default()
    };
    db.disk_scans.insert_one(&stored).await.unwrap();
    let clean = CleanDisk {
      server: now.id.clone(),
      scan_id: stored.id,
      items: vec![CleanDiskItem {
        kind: DiskItemKind::Volume,
        id: String::from("data"),
      }],
    };
    let work = reserve_cleanup(before, &clean).await.unwrap();
    assert_eq!(work.server.info.public_key, "the new key");
  }
}
