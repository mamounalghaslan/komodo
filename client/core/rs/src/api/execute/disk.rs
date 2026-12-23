use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::{disk_scan::DiskItemKind, update::Update};

use super::KomodoExecuteRequest;

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/ScanDisk",
  description = "Find what Docker keeps on the disk of the target server without using it.",
  request_body(content = ScanDisk),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn scan_disk() {}

/// Find what Docker keeps on the disk of the target server without
/// using it. Deletes nothing. Response: [Update].
///
/// The result is stored as a
/// [DiskScan][crate::entities::disk_scan::DiskScan]. Refused while
/// another scan or cleanup runs on the server.
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct ScanDisk {
  /// Id or name
  pub server: String,
  /// A UUID, the same for all servers scanned together.
  pub run_id: String,
}

//

#[cfg(feature = "utoipa")]
#[utoipa::path(
  post,
  path = "/CleanDisk",
  description = "Delete unused Docker data which the latest scan of the target server found.",
  request_body(content = CleanDisk),
  responses(
    (status = 200, description = "The update", body = Update),
  ),
)]
pub fn clean_disk() {}

/// Delete unused Docker data which the latest scan of the target
/// server found. Response: [Update].
///
/// An item which is used again, or changed since the scan, is kept.
/// The update then counts as failed, and says which.
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, PartialEq, Resolve,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct CleanDisk {
  /// Id or name
  pub server: String,
  /// The id of the server's latest good scan.
  pub scan_id: String,
  /// The items of that scan to delete.
  pub items: Vec<CleanDiskItem>,
}

/// Names an item of a scan.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CleanDiskItem {
  pub kind: DiskItemKind,
  pub id: String,
}
