//! The stored disk scans, one document per server and scan. They are
//! only ever added. A cleanup marks the items it deleted, and changes
//! nothing else.

use std::collections::HashSet;

use anyhow::Context;
use database::mungos::{
  by_id::update_one_by_id,
  find::find_collect,
  mongodb::{
    bson::{Document, doc, from_document},
    options::FindOptions,
  },
};
use futures_util::future::try_join_all;
use komodo_client::entities::{
  disk_scan::{
    DiskItemKind, DiskScan, DiskScanPoint, DiskScanSummary,
    DiskTotals, FailedDiskScan,
  },
  komodo_timestamp,
};
use serde::{Deserialize, de::DeserializeOwned};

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
  find_latest_good(server_id, doc! {}).await
}

/// [latest_good], or only the `fields` of it when there are any. One
/// which can't be read is logged and passed over: it must not hide the
/// ones before it, or the other servers.
async fn find_latest_good<T: DeserializeOwned>(
  server_id: &str,
  fields: Document,
) -> anyhow::Result<Option<T>> {
  let scans = db_client().disk_scans.clone_with_type::<Document>();
  let mut filter = doc! { "server_id": server_id, "error": null };
  loop {
    let Some(document) = scans
      .find_one(filter.clone())
      .sort(doc! { "started_at": -1 })
      .projection(fields.clone())
      .await
      .context("Failed to query the latest scan")?
    else {
      return Ok(None);
    };
    let id = document.get("_id").cloned();
    let started_at = document.get("started_at").cloned();
    match from_document(document) {
      Ok(scan) => return Ok(Some(scan)),
      Err(e) => warn!(
        "Failed to read the disk scan {id:?} of server {server_id} | {e:#}"
      ),
    }
    let Some(started_at) = started_at else {
      return Ok(None);
    };
    filter.insert("started_at", doc! { "$lt": started_at });
  }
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

/// The summaries of the servers with these ids which were scanned.
pub async fn list_summaries(
  servers: impl IntoIterator<Item = String>,
) -> anyhow::Result<Vec<DiskScanSummary>> {
  let summaries =
    try_join_all(servers.into_iter().map(|id| async move {
      let bytes = latest_bytes(&id).await?;
      let failed = latest_failure(&id).await?;
      anyhow::Ok((bytes.is_some() || failed.is_some()).then_some(
        DiskScanSummary {
          server_id: id,
          bytes,
          failed,
        },
      ))
    }))
    .await?;
  Ok(summaries.into_iter().flatten().collect())
}

/// What can be freed on the server by its latest good scan. Summed
/// from the items like for the page which lists them: both show the
/// same number. Reads no more of them, as a scan can be megabytes.
async fn latest_bytes(
  server_id: &str,
) -> anyhow::Result<Option<i64>> {
  #[derive(Deserialize)]
  struct Found {
    #[serde(default)]
    items: Vec<FoundItem>,
  }
  #[derive(Deserialize)]
  struct FoundItem {
    /// A scan with a kind not known here is passed over for the page
    /// too.
    #[serde(rename = "kind")]
    _kind: DiskItemKind,
    #[serde(default)]
    bytes: i64,
    #[serde(default)]
    deleted_at: Option<i64>,
  }
  let fields = doc! {
    "started_at": 1,
    "items.kind": 1,
    "items.bytes": 1,
    "items.deleted_at": 1,
  };
  let scan = find_latest_good::<Found>(server_id, fields).await?;
  Ok(scan.map(|scan| {
    scan
      .items
      .iter()
      .filter(|item| item.deleted_at.is_none())
      .map(|item| item.bytes)
      .sum()
  }))
}

/// The latest scan of the server, if that is one which failed. The
/// index of the scans has all of it.
async fn latest_failure(
  server_id: &str,
) -> anyhow::Result<Option<FailedDiskScan>> {
  #[derive(Deserialize)]
  struct Found {
    started_at: i64,
    error: Option<String>,
  }
  let latest = db_client()
    .disk_scans
    .clone_with_type::<Found>()
    .find_one(doc! { "server_id": server_id })
    .sort(doc! { "started_at": -1 })
    .projection(doc! { "_id": 0, "started_at": 1, "error": 1 })
    .await
    .context("Failed to query the latest scan")?;
  Ok(latest.and_then(|Found { started_at, error }| {
    error.map(|error| FailedDiskScan { started_at, error })
  }))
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

/// The filter and projection of [history]. The index of the scans has
/// all of it, so no document is read. That is also why failed scans
/// aren't filtered out here: MongoDB reads the document to tell
/// whether a field is null.
pub fn history_query(
  server_ids: Option<Vec<String>>,
) -> (Document, Document) {
  let servers = match server_ids {
    Some(ids) => doc! { "$in": ids },
    // All of them, in a way which uses the index.
    None => doc! { "$gte": "" },
  };
  (
    doc! { "server_id": servers },
    doc! {
      "_id": 0,
      "server_id": 1,
      "started_at": 1,
      "run_id": 1,
      "totals.bytes": 1,
      "error": 1,
    },
  )
}

/// What the good scans found, oldest first. Of all servers when there
/// are no `server_ids`. One which can't be read is left out: it must
/// not hide the others.
pub async fn history(
  server_ids: Option<Vec<String>>,
) -> anyhow::Result<Vec<DiskScanPoint>> {
  /// What a document doesn't have is null in the index.
  #[derive(Deserialize)]
  struct Found {
    server_id: String,
    started_at: i64,
    run_id: Option<String>,
    totals: Option<FoundTotals>,
    error: Option<String>,
  }
  #[derive(Deserialize)]
  struct FoundTotals {
    bytes: Option<i64>,
  }
  let (filter, projection) = history_query(server_ids);
  let scans = find_collect(
    &db_client().disk_scans.clone_with_type::<Document>(),
    filter,
    FindOptions::builder().projection(projection).build(),
  )
  .await
  .context("Failed to query the scans")?;
  let mut points = scans
    .into_iter()
    .filter_map(|document| {
      from_document::<Found>(document.clone())
        .inspect_err(|e| {
          // Its server, start and run. Not its _id, which the index
          // doesn't have.
          warn!(
            "Left a disk scan out of the history: {document} | {e:#}"
          )
        })
        .ok()
    })
    .filter(|scan| scan.error.is_none())
    .map(|scan| DiskScanPoint {
      run_id: scan.run_id.unwrap_or_default(),
      server_id: scan.server_id,
      started_at: scan.started_at,
      bytes: scan
        .totals
        .and_then(|totals| totals.bytes)
        .unwrap_or_default(),
    })
    .collect::<Vec<_>>();
  points.sort_by_key(|point| point.started_at);
  Ok(points)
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
