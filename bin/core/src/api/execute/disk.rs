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
  Ok(DiskWork {
    reservation: disk::reserve_for_scan(&server).await?,
    server,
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
  let (scan, selected) =
    disk::select(&server, &request.scan_id, &request.items).await?;
  Ok(DiskWork {
    server,
    reservation,
    kind: Kind::Cleanup { scan, selected },
  })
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
