use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::disk_scan::{DiskScan, DiskScanPoint};

use super::KomodoReadRequest;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/ListLatestDiskScans",
  description = "List the latest good disk scan of each server.",
  request_body(content = ListLatestDiskScans),
  responses(
    (status = 200, description = "The latest scans", body = [DiskScan]),
  ),
)]
pub fn list_latest_disk_scans() {}

/// List the latest good disk scan of each server, under the server's
/// current name. A server which has none is left out.
/// Response: [ListLatestDiskScansResponse].
///
/// Shows what is there now: the items deleted by a cleanup since are
/// left out, of the totals too.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(ListLatestDiskScansResponse)]
#[error(mogh_error::Error)]
pub struct ListLatestDiskScans {}

#[typeshare]
pub type ListLatestDiskScansResponse = Vec<DiskScan>;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/ListDiskScanHistory",
  description = "List what every good disk scan found, oldest first.",
  request_body(content = ListDiskScanHistory),
  responses(
    (status = 200, description = "The scans", body = [DiskScanPoint]),
  ),
)]
pub fn list_disk_scan_history() {}

/// List what every good disk scan found, oldest first, as it was
/// measured. Response: [ListDiskScanHistoryResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoReadRequest)]
#[response(ListDiskScanHistoryResponse)]
#[error(mogh_error::Error)]
pub struct ListDiskScanHistory {
  /// Id or name. When not given, all servers the user can read. For a
  /// user who can read every server, that includes the deleted ones.
  pub server: Option<String>,
}

#[typeshare]
pub type ListDiskScanHistoryResponse = Vec<DiskScanPoint>;
