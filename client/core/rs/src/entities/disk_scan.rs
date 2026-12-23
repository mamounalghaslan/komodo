//! What Docker keeps on a server's disk without using it.
//!
//! Core stores these and never deletes them, so a field which one
//! side doesn't know (an older or newer agent, an old scan) must have
//! a default. Only what an item is, its kind and id, is required:
//! guessing either could delete the wrong thing.

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::I64;

/// The kinds of unused Docker data.
#[typeshare]
#[derive(
  Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum DiskItemKind {
  /// A stopped container.
  Container,
  /// An image which no running container uses.
  Image,
  /// A volume which no container refers to.
  Volume,
  /// Docker's own build cache, all of it as one item.
  BuildCache,
  /// A cache volume of GitLab Runner which no container refers to.
  CiCache,
}

/// Where an image came from, as far as Docker tells.
#[typeshare]
#[derive(
  Debug,
  Clone,
  Copy,
  Default,
  PartialEq,
  Eq,
  Hash,
  Serialize,
  Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum ImageOrigin {
  /// Docker doesn't say (older versions, Podman). It may be the only
  /// copy.
  #[default]
  Unknown,
  /// Built on the server. It may be the only copy.
  Built,
  /// Pulled from [DiskItem::registry].
  Pulled,
}

/// One unused Docker object, or the whole build cache.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct DiskItem {
  pub kind: DiskItemKind,
  /// The container or image id, the volume name, or `build-cache`.
  pub id: String,
  #[serde(default)]
  pub name: String,
  /// All tags of an image.
  #[serde(default)]
  pub tags: Vec<String>,
  /// How many objects this is: 1, except for the build cache.
  #[serde(default = "default_count")]
  pub count: u32,
  /// What deleting it frees, in bytes.
  #[serde(default)]
  pub bytes: I64,
  /// The compose project it belongs to.
  #[serde(default)]
  pub project: Option<String>,
  /// Unix timestamp in milliseconds.
  #[serde(default)]
  pub created_at: Option<I64>,
  /// Unix timestamp in milliseconds. None when Docker doesn't record
  /// it.
  #[serde(default)]
  pub last_used_at: Option<I64>,
  /// The ids of the stopped containers which use the image. Docker
  /// keeps it until they are gone.
  #[serde(default)]
  pub blocked_by: Vec<String>,
  /// Where an image came from.
  #[serde(default)]
  pub origin: ImageOrigin,
  /// The registry a pulled image came from, eg. `docker.io`.
  #[serde(default)]
  pub registry: Option<String>,
  /// When a cleanup deleted it, Unix timestamp in milliseconds.
  #[serde(default)]
  pub deleted_at: Option<I64>,
  /// The Update of the cleanup which deleted it.
  #[serde(default)]
  pub update_id: Option<String>,
}

fn default_count() -> u32 {
  1
}

/// The disk which holds Docker's data.
#[typeshare]
#[derive(
  Debug, Clone, Default, PartialEq, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct DockerDisk {
  pub mount: String,
  pub used_bytes: I64,
  pub total_bytes: I64,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_item_with_only_a_kind_and_an_id_loads() {
    let item: DiskItem =
      serde_json::from_str(r#"{"kind":"Volume","id":"data"}"#)
        .unwrap();
    assert_eq!(item.kind, DiskItemKind::Volume);
    assert_eq!(item.id, "data");
    assert_eq!(item.count, 1);
    assert_eq!(item.origin, ImageOrigin::Unknown);
    assert_eq!(item.deleted_at, None);
  }

  #[test]
  fn an_item_without_a_kind_or_an_id_is_refused() {
    for item in [r#"{"id":"data"}"#, r#"{"kind":"Volume"}"#] {
      assert!(serde_json::from_str::<DiskItem>(item).is_err());
    }
  }

  #[test]
  fn a_disk_with_missing_or_new_fields_loads() {
    let disk: DockerDisk =
      serde_json::from_str(r#"{"mount":"/","added_later":1}"#)
        .unwrap();
    assert_eq!(disk.mount, "/");
    assert_eq!(disk.total_bytes, 0);
  }
}
