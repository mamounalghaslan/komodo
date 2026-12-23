//! What Docker keeps on a server's disk without using it.
//!
//! Core stores these and never deletes them, so a field which one
//! side doesn't know (an older or newer agent, an old scan) must have
//! a default. Only what an item is, its kind and id, is required:
//! guessing either could delete the wrong thing.

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::{I64, MongoId};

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

/// How many items of a kind there are, and what deleting them frees.
#[typeshare]
#[derive(
  Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct DiskKindTotal {
  pub count: u32,
  pub bytes: I64,
}

#[typeshare]
#[derive(
  Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct DiskTotals {
  pub containers: DiskKindTotal,
  pub images: DiskKindTotal,
  pub volumes: DiskKindTotal,
  pub build_cache: DiskKindTotal,
  pub ci_cache: DiskKindTotal,
  /// Of all kinds together.
  pub bytes: I64,
}

impl DiskTotals {
  pub fn of(items: &[DiskItem]) -> DiskTotals {
    let mut totals = DiskTotals::default();
    for item in items {
      let kind = match item.kind {
        DiskItemKind::Container => &mut totals.containers,
        DiskItemKind::Image => &mut totals.images,
        DiskItemKind::Volume => &mut totals.volumes,
        DiskItemKind::BuildCache => &mut totals.build_cache,
        DiskItemKind::CiCache => &mut totals.ci_cache,
      };
      kind.count += item.count;
      kind.bytes += item.bytes;
      totals.bytes += item.bytes;
    }
    totals
  }
}

/// One scan of one server.
#[typeshare]
#[derive(
  Debug, Clone, Default, PartialEq, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
  feature = "mongo",
  derive(mongo_indexed::derive::MongoIndexed)
)]
// The scans of a server, latest first. The fields after these are for
// the chart of all scans, which reads the index alone: the documents
// can be megabytes each.
#[cfg_attr(feature = "mongo", doc_index({ "server_id": 1, "started_at": -1, "run_id": 1, "totals.bytes": 1, "error": 1 }))]
pub struct DiskScan {
  /// The Mongo ID of the scan.
  /// This field is de/serialized from/to JSON as
  /// `{ "_id": { "$oid": "..." }, ...(rest of serialized DiskScan) }`
  #[serde(
    default,
    rename = "_id",
    skip_serializing_if = "String::is_empty",
    with = "bson::serde_helpers::hex_string_as_object_id"
  )]
  pub id: MongoId,
  /// The same for all servers scanned by one click.
  #[serde(default)]
  pub run_id: String,
  pub server_id: String,
  /// The server's name at the time of the scan.
  #[serde(default)]
  pub server_name: String,
  /// Unix timestamp in milliseconds.
  pub started_at: I64,
  /// Unix timestamp in milliseconds.
  #[serde(default)]
  pub finished_at: Option<I64>,
  /// Why the scan failed. It then has no totals and items.
  #[serde(default)]
  pub error: Option<String>,
  /// The disk which holds Docker's data. None when the agent can't
  /// tell which one it is.
  #[serde(default)]
  pub disk: Option<DockerDisk>,
  /// What the scan found, stored as it was measured: a cleanup
  /// doesn't change it.
  #[serde(default)]
  pub totals: DiskTotals,
  #[serde(default)]
  pub items: Vec<DiskItem>,
  /// What was left out of the items and why, each a sentence for the
  /// admin.
  #[serde(default)]
  pub notes: Vec<String>,
}

/// How the disk scans of a server stand, without the items they found.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct DiskScanSummary {
  pub server_id: String,
  /// What can be freed now: [DiskTotals::bytes] of the latest good
  /// scan, without what was deleted since. None when there is none.
  #[serde(default)]
  pub bytes: Option<I64>,
  /// The latest scan, if that failed.
  #[serde(default)]
  pub failed: Option<FailedDiskScan>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct FailedDiskScan {
  /// Unix timestamp in milliseconds.
  pub started_at: I64,
  pub error: String,
}

/// What one scan of the past found, for the chart of them.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct DiskScanPoint {
  #[serde(default)]
  pub run_id: String,
  pub server_id: String,
  /// Unix timestamp in milliseconds.
  pub started_at: I64,
  /// [DiskTotals::bytes], as measured.
  pub bytes: I64,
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

  #[test]
  fn a_scan_document_without_new_fields_loads() {
    let scan: DiskScan = serde_json::from_str(
      r#"{
        "_id": { "$oid": "6ab76b3323c3b491d855ea29" },
        "server_id": "s",
        "started_at": 5,
        "totals": { "images": { "count": 1 }, "added_later": 1 },
        "items": [{ "kind": "Image", "id": "a" }],
        "added_later": true
      }"#,
    )
    .unwrap();
    assert_eq!(scan.id, "6ab76b3323c3b491d855ea29");
    assert_eq!(scan.totals.images.count, 1);
    assert_eq!(scan.totals.bytes, 0);
    assert_eq!(scan.items.len(), 1);
    assert_eq!(scan.notes, Vec::<String>::new());
    assert_eq!(scan.error, None);
  }

  #[test]
  fn totals_are_per_kind_and_together() {
    let item = |kind, count, bytes| DiskItem {
      kind,
      count,
      bytes,
      ..serde_json::from_str(r#"{"kind":"Image","id":"a"}"#).unwrap()
    };
    let totals = DiskTotals::of(&[
      item(DiskItemKind::Image, 1, 5),
      item(DiskItemKind::Image, 1, 6),
      item(DiskItemKind::BuildCache, 40, 100),
      item(DiskItemKind::CiCache, 1, 1000),
    ]);
    assert_eq!((totals.images.count, totals.images.bytes), (2, 11));
    assert_eq!(totals.build_cache.count, 40);
    assert_eq!(totals.ci_cache.bytes, 1000);
    assert_eq!(totals.volumes, DiskKindTotal::default());
    assert_eq!(totals.bytes, 1111);
  }
}
