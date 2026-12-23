use komodo_client::entities::{
  I64,
  disk_scan::{DiskItem, DiskItemKind, DockerDisk},
};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};

/// The error of a [ScanDisk] or [CleanDisk] which was refused because
/// another one runs: nothing was scanned or deleted. Core tells it from
/// other errors by this text.
pub const ALREADY_RUNNING: &str = "A disk scan or cleanup is already running on this server. Try again when it is done";

//

/// Finds what Docker keeps on the disk without using it. Deletes
/// nothing. Measuring many volumes can take minutes.
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(ScanDiskResponse)]
#[error(anyhow::Error)]
pub struct ScanDisk {}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ScanDiskResponse {
  /// The disk which holds Docker's data. None when the agent can't
  /// tell which one it is.
  #[serde(default)]
  pub disk: Option<DockerDisk>,
  /// Required, so that an answer without it isn't read as "nothing
  /// found".
  pub items: Vec<DiskItem>,
  /// What was left out of the items and why, each a sentence for the
  /// admin.
  #[serde(default)]
  pub notes: Vec<String>,
}

//

/// Deletes unused Docker data, each item by its exact id and only if
/// it is still unused. Items which aren't are skipped, the others are
/// still deleted.
#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(CleanDiskResponse)]
#[error(anyhow::Error)]
pub struct CleanDisk {
  pub items: Vec<CleanItem>,
}

/// What to delete, as a scan found it.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CleanItem {
  pub kind: DiskItemKind,
  /// [DiskItem::id]
  pub id: String,
  /// [DiskItem::created_at]. A volume is only deleted when it is
  /// still the one created then.
  #[serde(default)]
  pub created_at: Option<I64>,
  /// [DiskItem::tags]. An image which has another tag by now is not
  /// deleted.
  #[serde(default)]
  pub tags: Vec<String>,
  /// [DiskItem::digests]. An image which was pulled by another digest
  /// since is not deleted. Not checked when it is None.
  #[serde(default)]
  pub digests: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CleanDiskResponse {
  /// One for each item, in the order they were deleted in.
  pub results: Vec<CleanResult>,
  /// The free bytes of the disk which holds Docker's data, before and
  /// after. None when the agent can't tell which one it is.
  #[serde(default)]
  pub free_before: Option<I64>,
  #[serde(default)]
  pub free_after: Option<I64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CleanResult {
  pub kind: DiskItemKind,
  pub id: String,
  pub outcome: CleanOutcome,
  /// The tags which were removed although the image was not deleted.
  #[serde(default)]
  pub removed_tags: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum CleanOutcome {
  Deleted,
  /// It was gone before.
  AlreadyGone,
  /// Not deleted: the container named `by` uses it. For a container,
  /// that is itself: it was started again.
  InUse {
    by: String,
  },
  /// Not deleted: it is another volume with the same name, or the
  /// image got a tag, or was pulled by its digest, since the scan.
  Changed,
  /// Not deleted, or Docker didn't confirm it.
  Failed {
    error: String,
  },
}
