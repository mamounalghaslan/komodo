//! Disk scans and cleanups: asks a server's agent, stores what it
//! found, and tells the admin in the Update what happened.

use std::collections::{BTreeSet, HashMap};

use anyhow::anyhow;
use formatting::format_serror;
use komodo_client::{
  api::execute::CleanDiskItem,
  entities::{
    disk_scan::{DiskItem, DiskItemKind, DiskScan, DiskTotals},
    komodo_timestamp,
    server::Server,
    update::{Log, Update},
  },
};
use periphery_client::api::disk::{
  CleanDisk, CleanDiskResponse, CleanItem, CleanOutcome, CleanResult,
  ScanDisk, ScanDiskResponse,
};

use crate::{
  helpers::{
    periphery_client,
    status::{bad_request, conflict},
  },
  periphery::PeripheryClient,
  state::{action_states, periphery_connections},
};

pub mod store;

#[cfg(test)]
mod tests;

const SCAN_STAGE: &str = "Scan Disk";
const CLEAN_STAGE: &str = "Clean Disk";

/// Refuses (`409`) while a scan, a cleanup or anything else which
/// takes the server for itself runs on it.
pub async fn check_idle(server: &Server) -> anyhow::Result<()> {
  let state = action_states()
    .server
    .get_or_insert_default(&server.id)
    .await;
  if !state.busy()? {
    return Ok(());
  }
  let state = state.get()?;
  let running = if state.scanning_disk {
    "A disk scan"
  } else if state.cleaning_disk {
    "A disk cleanup"
  } else {
    "Another operation"
  };
  Err(conflict(format!(
    "{running} is running on {}. Try again when it is done.",
    server.name
  )))
}

/// The server's agent, once it is connected: until then nothing was
/// asked of it.
async fn connected_agent(
  server: &Server,
) -> anyhow::Result<PeripheryClient> {
  let agent = periphery_client(server).await?;
  periphery_connections().connected(&server.id).await?;
  Ok(agent)
}

/// Whether an agent from before 3.0 answered, which can't do this.
fn is_unknown_request(error: &anyhow::Error, request: &str) -> bool {
  format!("{error:#}")
    .contains(&format!("doesn't know the {request} request"))
}

// SCAN

/// Scans the server and stores the result, a failure too.
pub async fn scan(
  server: &Server,
  run_id: String,
  update: &mut Update,
) {
  let started_at = komodo_timestamp();
  // No time limit here: the agent has one, and a request ends when the
  // agent stops sending its pings.
  let res = async {
    connected_agent(server).await?.request(ScanDisk {}).await
  }
  .await
  .map_err(|e| {
    if is_unknown_request(&e, "ScanDisk") {
      anyhow!("Update this server's agent to scan its disk.")
    } else {
      e
    }
  });
  let mut scan = DiskScan {
    run_id,
    server_id: server.id.clone(),
    server_name: server.name.clone(),
    started_at,
    finished_at: Some(komodo_timestamp()),
    ..Default::default()
  };
  match res {
    Ok(ScanDiskResponse { disk, items, notes }) => {
      scan.totals = DiskTotals::of(&items);
      scan.disk = disk;
      scan.items = items;
      scan.notes = notes;
      update.push_simple_log(SCAN_STAGE, scan_text(&scan));
    }
    Err(e) => {
      scan.error = Some(error_text(&e));
      update.push_error_log(SCAN_STAGE, format_serror(&e.into()));
    }
  }
  if let Err(e) = store::insert(&scan).await {
    update.push_error_log(SCAN_STAGE, format_serror(&e.into()));
  }
}

/// The error as one line, without the technical note that it came from
/// the agent. The Update has all of it.
fn error_text(error: &anyhow::Error) -> String {
  error
    .chain()
    .map(ToString::to_string)
    .filter(|text| !text.starts_with("Decoded error message over"))
    .collect::<Vec<_>>()
    .join(": ")
}

fn scan_text(scan: &DiskScan) -> String {
  let totals = &scan.totals;
  let mut lines =
    vec![format!("{} can be freed", format_bytes(totals.bytes))];
  for (kind, total) in [
    ("Stopped containers", totals.containers),
    ("Unused images", totals.images),
    ("Unattached volumes", totals.volumes),
    ("Build cache", totals.build_cache),
    ("CI cache", totals.ci_cache),
  ] {
    lines.push(format!(
      "{kind}: {}, {}",
      total.count,
      format_bytes(total.bytes)
    ));
  }
  lines.extend(scan.notes.iter().cloned());
  lines.join("\n")
}

// CLEANUP

/// The server's latest good scan, and the places in its list of what
/// the request names. Refuses (`400`) any other scan, and items which
/// aren't in it or are deleted already.
pub async fn select(
  server: &Server,
  scan_id: &str,
  selected: &[CleanDiskItem],
) -> anyhow::Result<(DiskScan, Vec<usize>)> {
  if selected.is_empty() {
    return Err(bad_request("Nothing is selected."));
  }
  let scan = store::latest_good(&server.id)
    .await?
    .filter(|scan| scan.id == scan_id)
    .ok_or_else(|| {
      bad_request(format!(
        "This isn't the latest scan of {}. Load the page again and select from the latest one.",
        server.name
      ))
    })?;
  let places = scan
    .items
    .iter()
    .enumerate()
    .map(|(index, item)| ((item.kind, item.id.as_str()), index))
    .collect::<HashMap<_, _>>();
  let mut items = BTreeSet::new();
  for CleanDiskItem { kind, id } in selected {
    let index =
      *places.get(&(*kind, id.as_str())).ok_or_else(|| {
        bad_request(format!(
          "The latest scan of {} didn't find '{id}'.",
          server.name
        ))
      })?;
    let item = &scan.items[index];
    if item.deleted_at.is_some() {
      return Err(bad_request(format!(
        "{} is deleted already.",
        item_text(item)
      )));
    }
    items.insert(index);
  }
  Ok((scan, items.into_iter().collect()))
}

/// Has the agent delete the items at these places of the scan's list,
/// and marks those which are gone. Anything not deleted, or not
/// known to be, fails the Update.
pub async fn clean(
  server: &Server,
  scan: &DiskScan,
  selected: &[usize],
  update: &mut Update,
) {
  let agent = match connected_agent(server).await {
    Ok(agent) => agent,
    Err(e) => {
      let e = e.context("Nothing was deleted");
      update.push_error_log(CLEAN_STAGE, format_serror(&e.into()));
      return;
    }
  };
  // What the scan stored, not what the request says: the agent
  // compares it with what is there now.
  let items = selected
    .iter()
    .map(|index| &scan.items[*index])
    .map(|item| CleanItem {
      kind: item.kind,
      id: item.id.clone(),
      created_at: item.created_at,
      tags: item.tags.clone(),
    })
    .collect();
  let res = match agent.request(CleanDisk { items }).await {
    Ok(res) => res,
    Err(e) if is_unknown_request(&e, "CleanDisk") => {
      update.push_error_log(
        CLEAN_STAGE,
        "Update this server's agent to clean up its disk.",
      );
      return;
    }
    // Also when the agent itself answered with an error: it does so
    // too when its real answer got lost.
    Err(e) => {
      let e = e.context(
        "The agent didn't report what it did. Items may have been deleted: a new scan shows what is left",
      );
      update.push_error_log(CLEAN_STAGE, format_serror(&e.into()));
      CleanDiskResponse {
        results: Vec::new(),
        free_before: None,
        free_after: None,
      }
    }
  };

  let (log, gone) = cleanup_log(scan, selected, &res);
  update.logs.push(log);
  if let Err(e) =
    store::mark_deleted(&scan.id, &gone, &update.id).await
  {
    let e = e.context(
      "The scan still lists what was deleted, a new scan corrects it",
    );
    update.push_error_log(CLEAN_STAGE, format_serror(&e.into()));
  }
}

/// What happened to each selected item, and the places of those which
/// are gone.
fn cleanup_log(
  scan: &DiskScan,
  selected: &[usize],
  res: &CleanDiskResponse,
) -> (Log, Vec<usize>) {
  // In the order of deletion.
  let results = res
    .results
    .iter()
    .map(|result| ((result.kind, result.id.as_str()), result))
    .collect::<HashMap<_, _>>();
  let mut gone = Vec::new();
  let mut lines = Vec::new();
  for &index in selected {
    let item = &scan.items[index];
    let result = results.get(&(item.kind, item.id.as_str()));
    if result.is_some_and(|result| {
      matches!(
        result.outcome,
        CleanOutcome::Deleted | CleanOutcome::AlreadyGone
      )
    }) {
      gone.push(index);
    }
    lines.push(format!(
      "{} ({}): {}",
      item_text(item),
      format_bytes(item.bytes),
      result.map_or_else(
        || {
          String::from(
            "unknown, the agent didn't report it. It may be deleted",
          )
        },
        |result| result_text(result)
      )
    ));
  }
  let free = |bytes: Option<i64>| {
    bytes.map_or_else(|| String::from("unknown"), format_bytes)
  };
  lines.push(format!(
    "Free space before: {}, after: {}",
    free(res.free_before),
    free(res.free_after)
  ));
  let mut log = Log::simple(CLEAN_STAGE, lines.join("\n"));
  let kept = selected.len() - gone.len();
  if kept > 0 {
    log.success = false;
    log.stderr = format!(
      "Not deleted, or not known to be: {kept} of {}",
      selected.len()
    );
  }
  (log, gone)
}

fn result_text(result: &CleanResult) -> String {
  let text = match &result.outcome {
    CleanOutcome::Deleted => String::from("deleted"),
    CleanOutcome::AlreadyGone => String::from("was already gone"),
    CleanOutcome::InUse { .. }
      if result.kind == DiskItemKind::Container =>
    {
      String::from("kept, it was started again")
    }
    CleanOutcome::InUse { by } => {
      format!("kept, the container {by} uses it")
    }
    CleanOutcome::Changed if result.kind == DiskItemKind::Image => {
      String::from("kept, it has another tag since the scan")
    }
    CleanOutcome::Changed => String::from(
      "kept, it is another one with the same name since the scan",
    ),
    CleanOutcome::Failed { error } => format!("failed, {error}"),
  };
  if result.removed_tags.is_empty() {
    text
  } else {
    format!(
      "{text}. These tags of it were removed: {}",
      result.removed_tags.join(", ")
    )
  }
}

fn item_text(item: &DiskItem) -> String {
  let kind = match item.kind {
    DiskItemKind::Container => "Container",
    DiskItemKind::Image => "Image",
    DiskItemKind::Volume => "Volume",
    DiskItemKind::BuildCache => return String::from("Build cache"),
    DiskItemKind::CiCache => "CI cache",
  };
  let name = if item.tags.len() > 1 {
    item.tags.join(", ")
  } else if item.name.is_empty() {
    item.id.clone()
  } else {
    item.name.clone()
  };
  format!("{kind} {name}")
}

/// In units of 1000, as Docker shows sizes.
fn format_bytes(bytes: i64) -> String {
  let mut size = bytes as f64;
  for unit in ["B", "kB", "MB", "GB"] {
    // What would be shown as 1000.0 is 1 of the next.
    if size.abs() < 999.95 {
      return if unit == "B" {
        format!("{bytes} B")
      } else {
        format!("{size:.1} {unit}")
      };
    }
    size /= 1000.0;
  }
  format!("{size:.1} TB")
}
