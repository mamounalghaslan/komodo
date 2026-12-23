//! The stored disk scans, one document per server and scan. They are
//! only ever added. A cleanup marks the items it deleted, and changes
//! nothing else.

use std::collections::HashSet;

use anyhow::Context;
use database::mungos::{
  by_id::update_one_by_id,
  find::find_collect,
  mongodb::{
    bson::{Document, doc},
    options::FindOptions,
  },
};
use futures_util::future::try_join_all;
use komodo_client::entities::{
  disk_scan::{DiskItemKind, DiskScan, DiskScanPoint, DiskTotals},
  komodo_timestamp,
};
use serde::Deserialize;

use crate::state::db_client;

pub async fn insert(scan: &DiskScan) -> anyhow::Result<()> {
  db_client()
    .disk_scans
    .insert_one(scan)
    .await
    .context("Failed to store the scan")?;
  Ok(())
}

/// The latest scan of the server which didn't fail, as stored.
pub async fn latest_good(
  server_id: &str,
) -> anyhow::Result<Option<DiskScan>> {
  db_client()
    .disk_scans
    .find_one(doc! { "server_id": server_id, "error": null })
    .sort(doc! { "started_at": -1 })
    .await
    .context("Failed to query the latest scan")
}

/// The latest good scans of the `servers` (id and name), as they are
/// now: see [current].
pub async fn list_latest(
  servers: impl IntoIterator<Item = (String, String)>,
) -> anyhow::Result<Vec<DiskScan>> {
  let scans =
    try_join_all(servers.into_iter().map(|(id, name)| async move {
      anyhow::Ok(
        latest_good(&id).await?.map(|scan| current(scan, name)),
      )
    }))
    .await?;
  Ok(scans.into_iter().flatten().collect())
}

/// The scan without what was deleted since, under the server's name
/// of today.
fn current(mut scan: DiskScan, server_name: String) -> DiskScan {
  let (deleted, mut items) = std::mem::take(&mut scan.items)
    .into_iter()
    .partition::<Vec<_>, _>(|item| item.deleted_at.is_some());
  let deleted = deleted
    .into_iter()
    .filter(|item| item.kind == DiskItemKind::Container)
    .map(|item| item.id)
    .collect::<HashSet<_>>();
  for item in &mut items {
    item.blocked_by.retain(|id| !deleted.contains(id));
  }
  DiskScan {
    server_name,
    totals: DiskTotals::of(&items),
    items,
    ..scan
  }
}

/// What the good scans found, oldest first. Of all servers when there
/// are no `server_ids`.
pub async fn history(
  server_ids: Option<Vec<String>>,
) -> anyhow::Result<Vec<DiskScanPoint>> {
  /// Without the items, which can be megabytes.
  #[derive(Deserialize)]
  struct Found {
    #[serde(default)]
    run_id: String,
    server_id: String,
    started_at: i64,
    #[serde(default)]
    totals: DiskTotals,
  }
  let mut filter = doc! { "error": null };
  if let Some(ids) = server_ids {
    filter.insert("server_id", doc! { "$in": ids });
  }
  let scans = find_collect(
    &db_client().disk_scans.clone_with_type::<Found>(),
    filter,
    FindOptions::builder()
      .sort(doc! { "started_at": 1 })
      .projection(doc! {
        "run_id": 1,
        "server_id": 1,
        "started_at": 1,
        "totals": 1,
      })
      .build(),
  )
  .await
  .context("Failed to query the scans")?;
  Ok(
    scans
      .into_iter()
      .map(|scan| DiskScanPoint {
        run_id: scan.run_id,
        server_id: scan.server_id,
        started_at: scan.started_at,
        bytes: scan.totals.bytes,
      })
      .collect(),
  )
}

/// Marks the items at these places of the scan's list as deleted by
/// the cleanup of the Update. The list itself never changes, so the
/// places stay right.
pub async fn mark_deleted(
  scan_id: &str,
  items: &[usize],
  update_id: &str,
) -> anyhow::Result<()> {
  if items.is_empty() {
    return Ok(());
  }
  let now = komodo_timestamp();
  let mut set = Document::new();
  for index in items {
    set.insert(format!("items.{index}.deleted_at"), now);
    set.insert(format!("items.{index}.update_id"), update_id);
  }
  update_one_by_id(
    &db_client().disk_scans,
    scan_id,
    doc! { "$set": set },
    None,
  )
  .await
  .context("Failed to mark the deleted items in the scan")?;
  Ok(())
}
