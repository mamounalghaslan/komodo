use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::disk_scan::{
  DiskScan, DiskScanPoint, DiskScanSummary,
};

use super::KomodoReadRequest;

//

/// List the latest good disk scan of each server, under the server's
/// current name. A server which has none is left out.
/// Response: [ListLatestDiskScansResponse].
///
/// Shows what is there now: the items deleted by a cleanup since are
/// left out, of the totals too.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[empty_traits(KomodoReadRequest)]
#[response(ListLatestDiskScansResponse)]
#[error(mogh_error::Error)]
pub struct ListLatestDiskScans {}

#[typeshare]
pub type ListLatestDiskScansResponse = Vec<DiskScan>;

//

/// List what can be freed on each server, and why its latest disk scan
/// failed, if it did. A server never scanned is left out.
/// Response: [ListDiskScanSummariesResponse].
///
/// Without the items, which can be megabytes: [ListLatestDiskScans]
/// has them.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[empty_traits(KomodoReadRequest)]
#[response(ListDiskScanSummariesResponse)]
#[error(mogh_error::Error)]
pub struct ListDiskScanSummaries {}

#[typeshare]
pub type ListDiskScanSummariesResponse = Vec<DiskScanSummary>;

//

/// List what every good disk scan found, oldest first, as it was
/// measured. Response: [ListDiskScanHistoryResponse].
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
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
