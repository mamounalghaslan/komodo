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
    server::{Server, ServerActionState},
    update::{Log, Update},
  },
};
use mogh_resolver::HasResponse;
use periphery_client::api::disk::{
  ALREADY_RUNNING, CleanDisk, CleanDiskResponse, CleanItem,
  CleanOutcome, CleanResult, ScanDisk, ScanDiskResponse,
};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
  helpers::{
    action_state::OwnedUpdateGuard,
    periphery_client,
    status::{bad_request, conflict},
  },
  resource::periphery_before_v2_4,
  state::{action_states, periphery_connections},
};

pub mod store;

#[cfg(test)]
pub(crate) mod tests;

const SCAN_STAGE: &str = "Scan Disk";
const CLEAN_STAGE: &str = "Clean Disk";

/// The server is kept for a scan or cleanup until this is dropped.
pub type Reservation = OwnedUpdateGuard<ServerActionState>;

/// Keeps the server for a scan. Refuses (`409`) while a scan, a
/// cleanup or anything else which takes the server for itself runs
/// on it.
pub async fn reserve_for_scan(
  server: &Server,
) -> anyhow::Result<Reservation> {
  reserve(server, |state| &mut state.scanning_disk).await
}

/// [reserve_for_scan], for a cleanup.
pub async fn reserve_for_cleanup(
  server: &Server,
) -> anyhow::Result<Reservation> {
  reserve(server, |state| &mut state.cleaning_disk).await
}

/// Keeps the server for a rotation of its keys. It ends the connection
/// which a scan or cleanup would answer on. Gives what runs on the
/// server ("A disk scan") when it can't be kept.
pub async fn reserve_for_key_rotation(
  server: &Server,
) -> anyhow::Result<Result<Reservation, &'static str>> {
  try_reserve(server, |state| &mut state.rotating_keys).await
}

async fn reserve(
  server: &Server,
  flag: fn(&mut ServerActionState) -> &mut bool,
) -> anyhow::Result<Reservation> {
  try_reserve(server, flag).await?.map_err(|running| {
    conflict(format!(
      "{running} is already running on {}. Try again when it is done.",
      server.name
    ))
  })
}

async fn try_reserve(
  server: &Server,
  flag: fn(&mut ServerActionState) -> &mut bool,
) -> anyhow::Result<Result<Reservation, &'static str>> {
  let state = action_states()
    .server
    .get_or_insert_default(&server.id)
    .await;
  let reserved = state.clone().update_owned(
    move |state| *flag(state) = true,
    move |state| *flag(state) = false,
  );
  let state = state.get()?;
  Ok(reserved.map_err(|_| running(&state)))
}

/// What runs on the server, as the start of a sentence.
fn running(state: &ServerActionState) -> &'static str {
  if state.scanning_disk {
    "A disk scan"
  } else if state.cleaning_disk {
    "A disk cleanup"
  } else if state.rotating_keys {
    "A key rotation"
  } else {
    // It ended just now.
    "Another operation"
  }
}

/// Why there is no answer of the agent.
enum NoAnswer {
  /// It is from before 3.0, and can't do this.
  OldAgent,
  /// It did nothing: it couldn't be asked, or refused as another scan
  /// or cleanup runs there.
  NotDone(anyhow::Error),
  /// It was asked, and may have done it. Also when the agent answered
  /// with an error: it does so too when its real answer got lost.
  Unknown(anyhow::Error),
}

/// Sends the request to the server's agent. There is no time limit
/// here: the agent has its own, and a request ends when the agent
/// stops sending its pings.
async fn ask_agent<R>(
  server: &Server,
  request: R,
) -> Result<R::Response, NoAnswer>
where
  R: std::fmt::Debug + Serialize + HasResponse,
  R::Response: DeserializeOwned,
{
  let connect = async {
    let agent = periphery_client(server).await?;
    periphery_connections().connected(&server.id).await?;
    anyhow::Ok(agent)
  };
  // Its page shows the technical error, and keeps it up to date.
  let agent = connect.await.map_err(|_| {
    NoAnswer::NotDone(if server.config.enabled {
      anyhow!(
        "{} is offline. Its page shows the reason.",
        server.name
      )
    } else {
      anyhow!("{} is disabled.", server.name)
    })
  })?;
  // Those don't answer a request they don't know. Later ones do.
  if periphery_before_v2_4(server).await.is_some() {
    return Err(NoAnswer::OldAgent);
  }
  agent.request(request).await.map_err(|e| {
    let unknown =
      format!("doesn't know the {} request", R::req_type());
    let text = format!("{e:#}");
    if text.contains(&unknown) {
      NoAnswer::OldAgent
    } else if text.contains(ALREADY_RUNNING) {
      NoAnswer::NotDone(e)
    } else {
      NoAnswer::Unknown(e)
    }
  })
}

// SCAN

/// Scans the server and stores the result, a failure too.
pub async fn scan(
  server: &Server,
  run_id: String,
  update: &mut Update,
) {
  let started_at = komodo_timestamp();
  let res =
    ask_agent(server, ScanDisk {}).await.map_err(|e| match e {
      NoAnswer::OldAgent => {
        anyhow!("Update this server's agent to scan its disk.")
      }
      NoAnswer::NotDone(e) | NoAnswer::Unknown(e) => e,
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
    // Most likely it is too large. Without what it found it isn't, and
    // the Cleanup page shows why there is no new scan.
    let failed = DiskScan {
      error: scan.error.or_else(|| Some(error_text(&e))),
      totals: Default::default(),
      disk: None,
      items: Vec::new(),
      notes: Vec::new(),
      ..scan
    };
    if let Err(e) = store::insert(&failed).await {
      warn!("Failed to store why a scan failed | {e:#}");
    }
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
      digests: item.digests.clone(),
    })
    .collect();
  let res = match ask_agent(server, CleanDisk { items }).await {
    Ok(res) => res,
    Err(NoAnswer::OldAgent) => {
      update.push_error_log(
        CLEAN_STAGE,
        "Update this server's agent to clean up its disk.",
      );
      return;
    }
    Err(NoAnswer::NotDone(e)) => {
      let e = e.context("Nothing was deleted");
      update.push_error_log(CLEAN_STAGE, format_serror(&e.into()));
      return;
    }
    Err(NoAnswer::Unknown(e)) => {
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
///
/// The UI reads the result from these lines: `cleanupResult` in
/// `ui/src/lib/disk.ts` has to be changed with them, and with
/// [result_text]. A test here and one there pin the same lines.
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
      "{}{} ({}): {}",
      item_text(item),
      // Docker can't be told to delete only what the scan saw.
      if item.kind == DiskItemKind::BuildCache
        && result.is_some_and(|result| {
          result.outcome == CleanOutcome::Deleted
        })
      {
        ", also what was added since the scan"
      } else {
        ""
      },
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
  lines.push(free_text(res.free_before, res.free_after));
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

/// With the difference, which whole GB don't show.
fn free_text(before: Option<i64>, after: Option<i64>) -> String {
  let free = |bytes: Option<i64>| {
    bytes.map_or_else(|| String::from("unknown"), format_bytes)
  };
  let change = match before.zip(after) {
    Some((before, after)) if after > before => {
      format!(" ({} more)", format_bytes(after - before))
    }
    Some((before, after)) if after < before => {
      format!(" ({} less)", format_bytes(before - after))
    }
    _ => String::new(),
  };
  format!(
    "Free space before: {}, after: {}{change}",
    free(before),
    free(after)
  )
}

/// Read by the UI, see [cleanup_log].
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
      String::from(
        "kept, it got another tag or was pulled by its digest since the scan",
      )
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

/// As the pages show it: `fmtBytes` in `ui/src/lib/disk.ts`. The tests
/// of both have the same table.
fn format_bytes(bytes: i64) -> String {
  const KB: f64 = 1024.0;
  const MB: f64 = 1024.0 * KB;
  const GB: f64 = 1024.0 * MB;
  const TB: f64 = 1024.0 * GB;
  if bytes <= 0 {
    return String::from("0");
  }
  let size = bytes as f64;
  // The next unit from where rounding would show 1024 of this one.
  if size >= TB - GB / 2.0 {
    // Rounded first: formatting alone rounds 1.25 down.
    format!("{:.1} TB", (size / TB * 10.0).round() / 10.0)
  } else if size >= GB - MB / 2.0 {
    format!("{} GB", (size / GB).round())
  } else if size >= MB - KB / 2.0 {
    format!("{} MB", (size / MB).round())
  } else {
    format!("{} KB", (size / KB).round().max(1.0))
  }
}
