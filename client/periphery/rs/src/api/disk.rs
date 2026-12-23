use komodo_client::entities::disk_scan::{DiskItem, DockerDisk};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};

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
}
