//! Scans and cleanups through `/execute`, against a real MongoDB and
//! a stand-in for the agent at the other end of its connection.

use std::{
  collections::VecDeque,
  sync::{Arc, Mutex},
  time::Duration,
};

use anyhow::Context as _;
use database::mungos::mongodb::bson::{doc, oid::ObjectId};
use encoding::{
  CastBytes as _, Decode as _, Encode as _, EncodedChannel,
  EncodedJsonMessage, EncodedResponse, Response, WithChannel,
};
use mogh_error::StatusCode;
use mogh_resolver::Resolve;
use periphery_client::transport::{
  ResponseMessage, TransportMessage,
};
use serde_json::{Value, json};
use tegu_client::{
  api::{execute, read, write},
  entities::{
    Operation,
    disk_scan::DiskScanSummary,
    server::{
      PartialServerConfig, Server, ServerActionState, ServerConfig,
      ServerState,
    },
    update::UpdateStatus,
    user::{User, system_user},
  },
};

use crate::{
  api::{
    execute::{ExecuteRequest, inner_handler},
    read::ReadArgs,
    write::WriteArgs,
  },
  connection::{PeripheryConnection, PeripheryConnectionArgs},
  helpers::{status::marked_status, update::find_update},
  resource::{self, ServerKeyRotation},
  state::{
    CachedServerStatus, db_client, init_test_db_client,
    server_status_cache,
  },
};

use super::*;

const RUN: &str = "0b6c7c0e-3f0b-4a51-9a4e-6d3f6f9f2f10";

/// What the stand-in does with the next scan or cleanup.
enum Answer {
  Ok(Value),
  Err(&'static str),
  /// Sends a ping, and ends the connection.
  Drop,
}

#[derive(Default)]
pub(crate) struct Agent {
  answers: Mutex<VecDeque<Answer>>,
  /// The answer to every poll. While `None`, polls fail.
  pub(crate) poll: Mutex<Option<Value>>,
  /// The scans and cleanups it was asked for.
  asked: Mutex<Vec<Value>>,
  /// While set, no answer is given.
  hold: Mutex<bool>,
}

impl Agent {
  fn will(&self, answer: Answer) {
    self.answers.lock().unwrap().push_back(answer);
  }

  fn asked(&self) -> Vec<Value> {
    self.asked.lock().unwrap().clone()
  }

  /// Connects as the agent of the server.
  pub(crate) async fn connect(server: &Server) -> Arc<Agent> {
    let agent = Arc::new(Agent::default());
    let (connection, mut receiver) = periphery_connections()
      .insert(
        server.id.clone(),
        PeripheryConnectionArgs::from_server(server),
      )
      .await;
    connection.set_connected(true);
    let answering = agent.clone();
    tokio::spawn(async move {
      while let Ok(message) = receiver.recv().await {
        receiver.clear_buffer();
        let TransportMessage::Request(message) =
          message.decode().unwrap()
        else {
          panic!("expected a request");
        };
        let WithChannel { channel, data } =
          EncodedChannel::<Vec<u8>>::from_vec(message.into_vec())
            .decode()
            .unwrap();
        let request: Value = serde_json::from_slice(&data).unwrap();
        tokio::spawn(answering.clone().answer(
          connection.clone(),
          channel,
          request,
        ));
      }
    });
    agent
  }

  async fn answer(
    self: Arc<Self>,
    connection: Arc<PeripheryConnection>,
    channel: uuid::Uuid,
    request: Value,
  ) {
    let send =
      async |response: EncodedResponse<EncodedJsonMessage>| {
        let message = ResponseMessage::new(channel, response)
          .encode()
          .decode()
          .unwrap();
        connection.handle_incoming_message(message).await;
      };
    let poll = self.poll.lock().unwrap().clone();
    if request["type"] == "PollStatus"
      && let Some(answer) = poll
    {
      let json =
        EncodedJsonMessage::from_vec(answer.to_string().into_bytes());
      return send(Response::Ok(json).encode()).await;
    }
    // The refresh of the server after a cleanup.
    if !["ScanDisk", "CleanDisk", "BeginPrivateKeyRotation"]
      .contains(&request["type"].as_str().unwrap())
    {
      return send((&anyhow!("not in this test")).encode()).await;
    }
    self.asked.lock().unwrap().push(request);
    while *self.hold.lock().unwrap() {
      send(Response::Pending.encode()).await;
      tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let answer = self.answers.lock().unwrap().pop_front();
    match answer.expect("not expected to be asked") {
      Answer::Ok(value) => {
        let json = EncodedJsonMessage::from_vec(
          value.to_string().into_bytes(),
        );
        send(Response::Ok(json).encode()).await
      }
      Answer::Err(error) => send((&anyhow!(error)).encode()).await,
      Answer::Drop => {
        send(Response::Pending.encode()).await;
        connection.set_connected(false);
      }
    }
  }
}

async fn init(name: &str) {
  crate::encryption::init_test_keys();
  init_test_db_client(name).await;
}

async fn server(name: &str) -> Server {
  let server = Server {
    id: ObjectId::new().to_hex(),
    name: name.to_string(),
    config: ServerConfig {
      enabled: true,
      ..Default::default()
    },
    ..Default::default()
  };
  db_client().servers.insert_one(&server).await.unwrap();
  server
}

fn admin() -> User {
  system_user().to_owned()
}

/// Waits for the Update to complete, then reads it.
async fn poll_update_until_complete(
  update_id: &str,
) -> anyhow::Result<Update> {
  loop {
    tokio::time::sleep(Duration::from_millis(200)).await;
    let update = find_update(update_id)
      .await?
      .context("No update found at given ID")?;
    if update.status == UpdateStatus::Complete {
      return Ok(update);
    }
  }
}

/// The finished Update, or the error the caller of `/execute` gets.
async fn run(
  request: ExecuteRequest,
) -> Result<Update, mogh_error::Error> {
  let update = start(request).await?;
  Ok(poll_update_until_complete(&update.id).await.unwrap())
}

async fn start(
  request: ExecuteRequest,
) -> Result<Update, mogh_error::Error> {
  inner_handler(request, admin())
    .await
    .map_err(|e| marked_status(e.into()))
}

fn scan_request(server: &Server) -> ExecuteRequest {
  ExecuteRequest::ScanDisk(execute::ScanDisk {
    server: server.id.clone(),
    run_id: RUN.to_string(),
  })
}

fn clean_request(
  server: &Server,
  scan_id: &str,
  items: &[(DiskItemKind, &str)],
) -> ExecuteRequest {
  ExecuteRequest::CleanDisk(execute::CleanDisk {
    server: server.id.clone(),
    scan_id: scan_id.to_string(),
    items: items
      .iter()
      .map(|(kind, id)| CleanDiskItem {
        kind: *kind,
        id: id.to_string(),
      })
      .collect(),
  })
}

/// A container and the image it blocks, a volume and the build cache.
fn found() -> Value {
  json!({
    "disk": { "mount": "/", "used_bytes": 60, "total_bytes": 100 },
    "items": [
      { "kind": "Container", "id": "c1", "name": "old-web", "bytes": 5 },
      {
        "kind": "Image", "id": "i1", "name": "app:1",
        "tags": ["app:1", "app:latest"],
        "digests": ["app@sha256:1dc8"], "bytes": 3_000_000,
        "created_at": 7, "blocked_by": ["c1"],
      },
      {
        "kind": "Volume", "id": "data", "name": "data",
        "bytes": 2_500_000_000i64, "created_at": 8,
      },
      { "kind": "BuildCache", "id": "build-cache", "count": 40, "bytes": 1000 },
    ],
    "notes": ["Images are left out, because of a pod"],
  })
}

const FOUND_BYTES: i64 = 5 + 3_000_000 + 2_500_000_000 + 1000;

async fn latest() -> Vec<DiskScan> {
  read::ListLatestDiskScans {}
    .resolve(&ReadArgs)
    .await
    .unwrap_or_else(|e| panic!("{:#}", e.error))
}

async fn history(
  server: Option<&Server>,
) -> Vec<tegu_client::entities::disk_scan::DiskScanPoint> {
  read::ListDiskScanHistory {
    server: server.map(|server| server.id.clone()),
  }
  .resolve(&ReadArgs)
  .await
  .unwrap_or_else(|e| panic!("{:#}", e.error))
}

async fn summaries() -> Vec<DiskScanSummary> {
  read::ListDiskScanSummaries {}
    .resolve(&ReadArgs)
    .await
    .unwrap_or_else(|e| panic!("{:#}", e.error))
}

async fn stored_scans() -> u64 {
  db_client()
    .disk_scans
    .count_documents(doc! {})
    .await
    .unwrap()
}

async fn stored_updates() -> u64 {
  db_client().updates.count_documents(doc! {}).await.unwrap()
}

/// What the logs say, without the markup of the errors.
fn text(update: &Update) -> String {
  update.logs.iter().map(Log::combined).collect()
}

/// A server with one good scan of [found].
async fn scanned_server(
  name: &str,
) -> (Server, Arc<Agent>, DiskScan) {
  init(name).await;
  let server = server("web-1").await;
  let agent = Agent::connect(&server).await;
  agent.will(Answer::Ok(found()));
  let update = run(scan_request(&server)).await.unwrap();
  assert!(update.success, "{}", text(&update));
  let scan = latest().await.remove(0);
  (server, agent, scan)
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_failed_scan_keeps_the_last_good_one() {
  let (server, agent, good) = scanned_server("disk_failed").await;
  assert_eq!(good.run_id, RUN);
  assert_eq!(good.server_name, "web-1");
  assert_eq!(good.totals.bytes, FOUND_BYTES);
  assert_eq!(good.totals.build_cache.count, 40);
  assert_eq!(good.disk.as_ref().unwrap().total_bytes, 100);
  assert_eq!(good.notes.len(), 1);
  assert!(good.finished_at.unwrap() >= good.started_at);

  agent.will(Answer::Err("Docker isn't running"));
  let update = run(scan_request(&server)).await.unwrap();
  assert!(!update.success);
  assert_eq!(update.operation, Operation::ScanDisk);
  assert!(text(&update).contains("Docker isn't running"));

  assert_eq!(latest().await, [good]);
  assert_eq!(history(None).await.len(), 1);
  let failed = db_client()
    .disk_scans
    .find_one(doc! { "error": { "$ne": null } })
    .await
    .unwrap()
    .unwrap();
  assert_eq!(failed.error.as_deref(), Some("Docker isn't running"));
  assert_eq!(failed.totals, DiskTotals::default());

  // One which can't be reached: failed and stored too.
  periphery_connections().remove(&server.id).await;
  let update = run(scan_request(&server)).await.unwrap();
  assert!(!update.success);
  assert_eq!(stored_scans().await, 3);
  assert_eq!(latest().await.len(), 1);
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn the_summary_has_the_total_and_the_last_failure() {
  let (server, agent, scan) = scanned_server("disk_summary").await;
  // Never scanned: left out.
  self::server("web-2").await;
  let good = |bytes| DiskScanSummary {
    server_id: server.id.clone(),
    bytes: Some(bytes),
    failed: None,
  };
  assert_eq!(summaries().await, [good(FOUND_BYTES)]);

  // Without what a cleanup deleted, like the scan itself.
  agent.will(Answer::Ok(json!({
    "results": [
      { "kind": "Volume", "id": "data", "outcome": "Deleted" },
    ],
  })));
  let request = clean_request(
    &server,
    &scan.id,
    &[(DiskItemKind::Volume, "data")],
  );
  assert!(run(request).await.unwrap().success);
  let left = FOUND_BYTES - 2_500_000_000;
  assert_eq!(latest().await[0].totals.bytes, left);
  assert_eq!(summaries().await, [good(left)]);

  // A failure keeps the total of the good one.
  agent.will(Answer::Err("Docker isn't running"));
  assert!(!run(scan_request(&server)).await.unwrap().success);
  let [summary] = summaries().await.try_into().unwrap();
  assert_eq!(summary.bytes, Some(left));
  let failed = summary.failed.unwrap();
  assert_eq!(failed.error, "Docker isn't running");
  assert!(failed.started_at > scan.started_at);

  // And is forgotten after the next good one.
  agent.will(Answer::Ok(found()));
  assert!(run(scan_request(&server)).await.unwrap().success);
  assert_eq!(summaries().await, [good(FOUND_BYTES)]);
}

/// The dashboard asks for them, and a scan can be megabytes.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn the_summary_reads_no_whole_scan() {
  use database::bson::Document;
  init("disk_summary_size").await;
  let server = server("web-1").await;
  let item = json!({ "kind": "Volume", "id": "a".repeat(1_000_000),
    "bytes": 7 });
  let scan = DiskScan {
    server_id: server.id.clone(),
    started_at: 5,
    items: vec![serde_json::from_value(item).unwrap()],
    ..Default::default()
  };
  store::insert(&scan).await.unwrap();

  let db = &db_client().db;
  db.run_command(doc! { "profile": 2 }).await.unwrap();
  let [summary] = summaries().await.try_into().unwrap();
  db.run_command(doc! { "profile": 0 }).await.unwrap();
  assert_eq!(summary.bytes, Some(7));
  let answers = database::mungos::find::find_collect(
    &db.collection::<Document>("system.profile"),
    doc! { "command.find": "DiskScan" },
    None,
  )
  .await
  .unwrap()
  .iter()
  .map(|answer| answer.get_i32("responseLength").unwrap())
  .collect::<Vec<_>>();
  // Of the latest good one, and the latest.
  assert_eq!(answers.len(), 2);
  assert!(answers.iter().all(|bytes| *bytes < 1000), "{answers:?}");
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_server_whose_only_scan_failed_has_a_summary() {
  init("disk_summary_failed").await;
  let server = server("web-1").await;
  let agent = Agent::connect(&server).await;
  agent.will(Answer::Err("Docker isn't running"));
  assert!(!run(scan_request(&server)).await.unwrap().success);
  assert_eq!(latest().await, []);
  let [summary] = summaries().await.try_into().unwrap();
  assert_eq!(summary.bytes, None);
  assert_eq!(summary.failed.unwrap().error, "Docker isn't running");
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn scans_are_never_overwritten() {
  let (server, agent, first) =
    scanned_server("disk_overwritten").await;
  for _ in 0..2 {
    agent.will(Answer::Ok(json!({ "items": [] })));
    let update = run(scan_request(&server)).await.unwrap();
    assert!(update.success, "{}", text(&update));
  }
  assert_eq!(stored_scans().await, 3);
  let bytes = |points: Vec<_>| {
    points
      .into_iter()
      .map(
        |point: tegu_client::entities::disk_scan::DiskScanPoint| {
          point.bytes
        },
      )
      .collect::<Vec<_>>()
  };
  assert_eq!(bytes(history(None).await), [FOUND_BYTES, 0, 0]);
  assert_eq!(bytes(history(Some(&server)).await).len(), 3);
  let latest = latest().await;
  assert_eq!(latest.len(), 1);
  assert_ne!(latest[0].id, first.id);
  assert_eq!(latest[0].items, []);
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn cleaned_items_leave_the_current_numbers_but_not_the_history()
{
  let (server, agent, scan) = scanned_server("disk_cleaned").await;
  // Not in the order of the request.
  agent.will(Answer::Ok(json!({
    "results": [
      { "kind": "Container", "id": "c1", "outcome": "Deleted" },
      { "kind": "Volume", "id": "data", "outcome": "AlreadyGone" },
    ],
    "free_before": 1_000_000_000,
    "free_after": 3_500_000_000i64,
  })));
  let update = run(clean_request(
    &server,
    &scan.id,
    &[
      (DiskItemKind::Volume, "data"),
      (DiskItemKind::Container, "c1"),
    ],
  ))
  .await
  .unwrap();
  let log = text(&update);
  assert!(update.success, "{log}");
  assert_eq!(update.operation, Operation::CleanDisk);
  assert!(log.contains("Container old-web (1 KB): deleted"), "{log}");
  assert!(
    log.contains("Volume data (2 GB): was already gone"),
    "{log}"
  );

  let now = latest().await.remove(0);
  assert_eq!(now.id, scan.id);
  assert_eq!(
    now.items.iter().map(|item| &item.id).collect::<Vec<_>>(),
    ["i1", "build-cache"]
  );
  assert_eq!(now.totals.bytes, 3_001_000);
  assert_eq!(now.totals.volumes.count, 0);
  // Its container is gone.
  assert_eq!(now.items[0].blocked_by, Vec::<String>::new());

  assert_eq!(history(None).await[0].bytes, FOUND_BYTES);
  let stored = store::latest_good(&server.id).await.unwrap().unwrap();
  assert_eq!(stored.totals.bytes, FOUND_BYTES);
  assert_eq!(stored.items.len(), 4);
  for item in &stored.items {
    let deleted = ["c1", "data"].contains(&item.id.as_str());
    assert_eq!(item.deleted_at.is_some(), deleted, "{}", item.id);
    assert_eq!(
      item.update_id,
      deleted.then(|| update.id.clone()),
      "{}",
      item.id
    );
  }
  assert_eq!(stored_scans().await, 1);
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn items_not_in_the_scan_are_refused() {
  use DiskItemKind::*;
  let (server, agent, old) = scanned_server("disk_refused").await;
  agent.will(Answer::Ok(found()));
  run(scan_request(&server)).await.unwrap();
  let scan = latest().await.remove(0);
  agent.will(Answer::Ok(json!({
    "results": [{ "kind": "Container", "id": "c1", "outcome": "Deleted" }],
  })));
  run(clean_request(&server, &scan.id, &[(Container, "c1")]))
    .await
    .unwrap();
  // One which failed since isn't a good one.
  agent.will(Answer::Err("Docker isn't running"));
  run(scan_request(&server)).await.unwrap();
  let failed = db_client()
    .disk_scans
    .find_one(doc! { "error": { "$ne": null } })
    .await
    .unwrap()
    .unwrap();
  let other = self::server("web-2").await;
  Agent::connect(&other).await;

  let asked = agent.asked().len();
  let updates = stored_updates().await;
  for (server, scan_id, items) in [
    // Not found by the scan, also not under another kind.
    (&server, &scan.id, vec![(Image, "i1"), (Image, "i2")]),
    (&server, &scan.id, vec![(CiCache, "data")]),
    // Deleted already.
    (&server, &scan.id, vec![(Container, "c1")]),
    (&server, &scan.id, vec![]),
    // Not the latest good scan of the server.
    (&server, &old.id, vec![(Image, "i1")]),
    (&server, &failed.id, vec![(Image, "i1")]),
    (&server, &String::from("nonsense"), vec![(Image, "i1")]),
    (&other, &scan.id, vec![(Image, "i1")]),
  ] {
    let e = run(clean_request(server, scan_id, &items))
      .await
      .err()
      .unwrap_or_else(|| panic!("accepted {items:?}"));
    assert_eq!(e.status, StatusCode::BAD_REQUEST, "{:#}", e.error);
  }
  assert_eq!(agent.asked().len(), asked);
  assert_eq!(stored_updates().await, updates);

  let bad_run = ExecuteRequest::ScanDisk(execute::ScanDisk {
    server: server.id.clone(),
    run_id: String::from("mine"),
  });
  let e = run(bad_run).await.err().unwrap();
  assert_eq!(e.status, StatusCode::BAD_REQUEST);
}

/// The agent decides by the tags and the creation time whether an
/// item is still the one of the scan.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn the_agent_gets_the_items_as_the_scan_stored_them() {
  let (server, agent, scan) = scanned_server("disk_as_stored").await;
  agent.will(Answer::Ok(json!({ "results": [] })));
  let image = (DiskItemKind::Image, "i1");
  // Selected twice, sent once.
  run(clean_request(&server, &scan.id, &[image, image]))
    .await
    .unwrap();
  assert_eq!(
    agent.asked()[1],
    json!({
      "type": "CleanDisk",
      "params": { "items": [{
        "kind": "Image",
        "id": "i1",
        "created_at": 7,
        "tags": ["app:1", "app:latest"],
        "digests": ["app@sha256:1dc8"],
      }] },
    })
  );
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_second_scan_is_refused_while_one_runs() {
  let (server, agent, scan) = scanned_server("disk_second").await;
  let busy = async || {
    read::GetServerActionState {
      server: server.id.clone(),
    }
    .resolve(&ReadArgs)
    .await
    .unwrap_or_else(|e| panic!("{:#}", e.error))
  };
  *agent.hold.lock().unwrap() = true;
  let running = start(scan_request(&server)).await.unwrap();
  while agent.asked().len() < 2 {
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  assert!(busy().await.scanning_disk);

  let updates = stored_updates().await;
  for request in [
    scan_request(&server),
    clean_request(&server, &scan.id, &[(DiskItemKind::Image, "i1")]),
  ] {
    let e = run(request).await.err().unwrap();
    assert_eq!(e.status, StatusCode::CONFLICT, "{:#}", e.error);
    assert!(
      e.error
        .to_string()
        .contains("A disk scan is already running on web-1"),
      "{:#}",
      e.error
    );
  }
  assert_eq!(stored_updates().await, updates);
  assert_eq!(agent.asked().len(), 2);

  agent.will(Answer::Ok(found()));
  *agent.hold.lock().unwrap() = false;
  let update = poll_update_until_complete(&running.id).await.unwrap();
  assert!(update.success);
  assert!(!busy().await.scanning_disk);
  // Free for the next one.
  agent.will(Answer::Ok(found()));
  assert!(run(scan_request(&server)).await.unwrap().success);
}

async fn action_state(server: &Server) -> ServerActionState {
  action_states()
    .server
    .get_or_insert_default(&server.id)
    .await
    .get()
    .unwrap()
}

/// A double click: the second gets the 409 and leaves no Update.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn of_two_requests_at_once_one_is_refused() {
  let (server, agent, mut scan) =
    scanned_server("disk_at_once").await;
  for _ in 0..5 {
    let items = [(DiskItemKind::Image, "i1")];
    for cleanup in [false, true] {
      let second = if cleanup {
        clean_request(&server, &scan.id, &items)
      } else {
        scan_request(&server)
      };
      let asked = agent.asked().len();
      let updates = stored_updates().await;
      agent.will(Answer::Ok(found()));
      // The first still runs when the second comes.
      *agent.hold.lock().unwrap() = true;
      let (first, second) =
        tokio::join!(start(scan_request(&server)), start(second));
      let (started, refused) = match (first, second) {
        (Ok(update), Err(e)) => (update, e),
        // The cleanup may be the one which was first.
        (Err(e), Ok(update)) => (update, e),
        (first, second) => panic!(
          "not one of them was refused: {:?} | {:?}",
          first.map(|u| u.id).map_err(|e| e.error),
          second.map(|u| u.id).map_err(|e| e.error),
        ),
      };
      *agent.hold.lock().unwrap() = false;
      assert_eq!(refused.status, StatusCode::CONFLICT);
      poll_update_until_complete(&started.id).await.unwrap();
      assert_eq!(stored_updates().await, updates + 1);
      assert_eq!(agent.asked().len(), asked + 1);
      scan = latest().await.remove(0);
    }
  }
}

/// Every refusal gives the server back.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_refused_cleanup_leaves_the_server_free() {
  let (server, _agent, scan) = scanned_server("disk_free").await;
  for items in [vec![], vec![(DiskItemKind::Image, "other")]] {
    let request = clean_request(&server, &scan.id, &items);
    assert!(run(request).await.is_err());
    assert!(!action_state(&server).await.cleaning_disk);
  }
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_running_cleanup_keeps_the_server_for_itself() {
  let (server, agent, scan) =
    scanned_server("disk_cleanup_runs").await;
  let clean =
    clean_request(&server, &scan.id, &[(DiskItemKind::Image, "i1")]);
  *agent.hold.lock().unwrap() = true;
  let running = start(clean.clone()).await.unwrap();
  while agent.asked().len() < 2 {
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  assert!(action_state(&server).await.cleaning_disk);
  let updates = stored_updates().await;
  for request in [scan_request(&server), clean] {
    let e = run(request).await.err().unwrap();
    assert_eq!(e.status, StatusCode::CONFLICT);
    assert_eq!(
      e.error.to_string(),
      "A disk cleanup is already running on web-1. Try again when it is done."
    );
  }
  assert_eq!(stored_updates().await, updates);
  assert_eq!(agent.asked().len(), 2);
  assert!(save_region(&server).await.is_err());
  assert!(
    resource::delete::<Server>(&server.id, &admin())
      .await
      .is_err()
  );
  assert_eq!(
    resource::rotate_server_keys(&server).await.unwrap(),
    ServerKeyRotation::DiskWork("A disk cleanup")
  );

  agent.will(Answer::Ok(json!({
    "results": [{ "kind": "Image", "id": "i1", "outcome": "Deleted" }],
  })));
  *agent.hold.lock().unwrap() = false;
  let update = poll_update_until_complete(&running.id).await.unwrap();
  assert!(update.success, "{}", text(&update));
  assert!(!action_state(&server).await.cleaning_disk);
  save_region(&server).await.unwrap();
}

async fn save_region(server: &Server) -> anyhow::Result<Server> {
  let config = PartialServerConfig {
    region: Some(ObjectId::new().to_hex()),
    ..Default::default()
  };
  resource::update::<Server>(&server.id, config, &admin()).await
}

/// A scan only reads. But a rotation would end the connection it
/// answers on, and a deleted server has nobody to ask.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn settings_can_be_saved_during_a_scan() {
  let (server, agent, _) = scanned_server("disk_scan_runs").await;
  *agent.hold.lock().unwrap() = true;
  let running = start(scan_request(&server)).await.unwrap();
  while agent.asked().len() < 2 {
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  save_region(&server).await.unwrap();
  assert!(action_state(&server).await.scanning_disk);
  assert!(
    resource::delete::<Server>(&server.id, &admin())
      .await
      .is_err()
  );

  server_status_cache()
    .insert(
      server.id.clone(),
      CachedServerStatus {
        id: server.id.clone(),
        state: ServerState::Ok,
        ..Default::default()
      }
      .into(),
    )
    .await;
  let rotation = run(ExecuteRequest::RotateAllServerKeys(
    execute::RotateAllServerKeys {},
  ))
  .await
  .unwrap();
  let log = text(&rotation);
  assert!(rotation.success, "{log}");
  assert!(log.contains("A disk scan is running on it"), "{log}");
  let args = WriteArgs { user: admin() };
  let rotation = write::RotateServerKeys {
    server: server.id.clone(),
  }
  .resolve(&args)
  .await
  .unwrap_or_else(|e| panic!("{:#}", e.error));
  assert!(!rotation.success);
  let log = text(&rotation);
  assert!(log.contains("A disk scan is running"), "{log}");

  agent.will(Answer::Ok(found()));
  *agent.hold.lock().unwrap() = false;
  let update = poll_update_until_complete(&running.id).await.unwrap();
  assert!(update.success, "{}", text(&update));
}

/// The rotation ends the connection: a scan which started meanwhile
/// would lose its answer, and go on at the agent for up to half an
/// hour.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn nothing_starts_during_a_key_rotation() {
  let (server, agent, scan) = scanned_server("disk_rotation").await;
  agent.will(Answer::Err("not in this test"));
  *agent.hold.lock().unwrap() = true;
  let rotating = tokio::spawn({
    let server = server.clone();
    async move { resource::rotate_server_keys(&server).await }
  });
  while agent.asked().len() < 2 {
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  let updates = stored_updates().await;
  for request in [
    scan_request(&server),
    clean_request(&server, &scan.id, &[(DiskItemKind::Image, "i1")]),
  ] {
    let e = start(request).await.err().unwrap();
    assert_eq!(e.status, StatusCode::CONFLICT);
    assert_eq!(
      e.error.to_string(),
      "A key rotation is already running on web-1. Try again when it is done."
    );
  }
  assert_eq!(stored_updates().await, updates);
  assert_eq!(agent.asked().len(), 2);
  save_region(&server).await.unwrap();

  // Free again, also after one which failed.
  *agent.hold.lock().unwrap() = false;
  assert!(rotating.await.unwrap().is_err());
  agent.will(Answer::Ok(found()));
  assert!(run(scan_request(&server)).await.unwrap().success);
}

/// The browser went away before its request was answered.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_dropped_request_leaves_the_server_free() {
  let (server, agent, scan) = scanned_server("disk_dropped").await;
  let state = action_states()
    .server
    .get_or_insert_default(&server.id)
    .await;
  let asked = agent.asked().len();
  for request in [
    scan_request(&server),
    clean_request(&server, &scan.id, &[(DiskItemKind::Image, "i1")]),
  ] {
    let mut request = inner_handler(request, admin());
    // Until it has the server and waits for the database.
    while !state.busy().unwrap() {
      assert!(futures_util::poll!(&mut request).is_pending());
      tokio::task::yield_now().await;
    }
    drop(request);
    assert!(!state.busy().unwrap());
  }
  assert_eq!(agent.asked().len(), asked);
  agent.will(Answer::Ok(found()));
  assert!(run(scan_request(&server)).await.unwrap().success);
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn deleted_servers_leave_the_latest_scans() {
  let (server, ..) = scanned_server("disk_deleted_server").await;
  db_client()
    .servers
    .delete_one(doc! { "name": &server.name })
    .await
    .unwrap();
  assert_eq!(latest().await, []);
  // What was found once stays true.
  assert_eq!(history(None).await.len(), 1);
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn renamed_servers_show_their_new_name() {
  let (server, ..) = scanned_server("disk_renamed_server").await;
  db_client()
    .servers
    .update_one(
      doc! { "name": &server.name },
      doc! { "$set": { "name": "web-9" } },
    )
    .await
    .unwrap();
  assert_eq!(latest().await[0].server_name, "web-9");
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_skipped_item_fails_the_update() {
  use DiskItemKind::*;
  let (server, agent, scan) = scanned_server("disk_skipped").await;
  agent.will(Answer::Ok(json!({
    "results": [
      {
        "kind": "Container", "id": "c1",
        "outcome": { "InUse": { "by": "old-web" } },
      },
      {
        "kind": "Image", "id": "i1",
        "outcome": { "InUse": { "by": "new-web" } },
        "removed_tags": ["app:1"],
      },
      { "kind": "Volume", "id": "data", "outcome": "Deleted" },
    ],
    "free_before": 1_000_000_000,
    "free_after": 3_500_000_000i64,
  })));
  let update = run(clean_request(
    &server,
    &scan.id,
    &[
      (Container, "c1"),
      (Image, "i1"),
      (Volume, "data"),
      (BuildCache, "build-cache"),
    ],
  ))
  .await
  .unwrap();
  assert!(!update.success);
  assert_eq!(update.logs.len(), 1);
  assert_eq!(
    update.logs[0].stdout.lines().collect::<Vec<_>>(),
    [
      "Container old-web (1 KB): kept, it was started again",
      "Image app:1, app:latest (3 MB): kept, the container new-web uses it. These tags of it were removed: app:1",
      "Volume data (2 GB): deleted",
      "Build cache (1 KB): unknown, the agent didn't report it. It may be deleted",
      "Free space before: 954 MB, after: 3 GB (2 GB more)",
    ]
  );
  assert_eq!(
    update.logs[0].stderr,
    "Not deleted, or not known to be: 3 of 4"
  );
  // The others can be selected again.
  let left = latest().await.remove(0).items;
  assert_eq!(left.len(), 3);
}

/// The agent goes on deleting without Core.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_lost_connection_leaves_the_cleanup_unknown() {
  let (server, agent, scan) = scanned_server("disk_lost").await;
  let request =
    clean_request(&server, &scan.id, &[(DiskItemKind::Image, "i1")]);
  agent.will(Answer::Drop);
  let update = run(request.clone()).await.unwrap();
  let log = text(&update);
  assert!(!update.success);
  assert_eq!(update.status, UpdateStatus::Complete);
  assert!(
    log.contains(
      "Items may have been deleted: a new scan shows what is left"
    ),
    "{log}"
  );
  assert!(log.contains("Image app:1, app:latest (3 MB): unknown"));
  assert_eq!(latest().await, [scan]);

  // The agent is still gone: this time nothing was asked of it.
  let asked = agent.asked().len();
  let update = run(request).await.unwrap();
  let log = text(&update);
  assert!(!update.success);
  assert!(log.contains("Nothing was deleted"), "{log}");
  let offline =
    format!("{} is offline. Its page shows the reason.", server.name);
  assert!(log.contains(&offline), "{log}");
  assert!(!log.contains("may have been"), "{log}");
  assert_eq!(agent.asked().len(), asked);
}

/// Eg. one which Core lost the connection to.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn an_agent_which_is_busy_deleted_nothing() {
  let (server, agent, scan) = scanned_server("disk_busy_agent").await;
  agent.will(Answer::Err(ALREADY_RUNNING));
  let update = run(clean_request(
    &server,
    &scan.id,
    &[(DiskItemKind::Image, "i1")],
  ))
  .await
  .unwrap();
  let log = text(&update);
  assert!(!update.success);
  assert!(log.contains("Nothing was deleted"), "{log}");
  assert!(log.contains(ALREADY_RUNNING), "{log}");
  assert!(!log.contains("may "), "{log}");
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn an_old_agent_gets_a_clear_message() {
  let (server, agent, scan) = scanned_server("disk_old_agent").await;
  let message = "Update this server's agent to scan its disk.";
  for answer in [
    // As 2.4.0 answers.
    "Periphery v2.4.0 doesn't know the ScanDisk request: upgrade Periphery to the version of Core",
    // As an agent from 3.0 on does.
    "This agent (v3.0.0) doesn't know the ScanDisk request. Either Core is older and this agent no longer does this (from 3.0 on it only monitors and cleans up), or Core is newer: run the same version of both",
  ] {
    agent.will(Answer::Err(answer));
    let update = run(scan_request(&server)).await.unwrap();
    assert!(!update.success);
    assert!(text(&update).contains(message), "{}", text(&update));
    assert!(
      !text(&update).contains("doesn't know"),
      "{}",
      text(&update)
    );
  }
  let failed = db_client()
    .disk_scans
    .find_one(doc! { "error": message })
    .await
    .unwrap();
  assert!(failed.is_some());

  agent.will(Answer::Err(
    "Periphery v2.4.0 doesn't know the CleanDisk request: upgrade Periphery to the version of Core",
  ));
  let update = run(clean_request(
    &server,
    &scan.id,
    &[(DiskItemKind::Image, "i1")],
  ))
  .await
  .unwrap();
  assert!(!update.success);
  assert_eq!(
    update.logs[0].stderr,
    "Update this server's agent to clean up its disk."
  );
}

/// These don't answer what they don't know, so they aren't asked.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn an_agent_before_2_4_gets_the_same_message() {
  let (server, agent, scan) = scanned_server("disk_older").await;
  periphery_connections()
    .get(&server.id)
    .await
    .unwrap()
    .set_before_v2_4(Some(true));
  let asked = agent.asked().len();
  let update = run(scan_request(&server)).await.unwrap();
  assert!(!update.success);
  assert!(
    text(&update)
      .contains("Update this server's agent to scan its disk."),
    "{}",
    text(&update)
  );
  let update = run(clean_request(
    &server,
    &scan.id,
    &[(DiskItemKind::Image, "i1")],
  ))
  .await
  .unwrap();
  assert_eq!(
    update.logs[0].stderr,
    "Update this server's agent to clean up its disk."
  );
  assert_eq!(agent.asked().len(), asked);
}

/// Eg. written by a later version with a new kind of item.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn an_unreadable_scan_does_not_hide_the_others() {
  use database::bson::Document;
  let (first, _agent, good) = scanned_server("disk_unreadable").await;
  let second = server("web-2").await;
  let unreadable = |server: &Server, started_at: i64| {
    doc! {
      "server_id": &server.id,
      "started_at": started_at,
      "items": [{ "kind": "Added later", "id": "a" }],
    }
  };
  db_client()
    .disk_scans
    .clone_with_type::<Document>()
    .insert_many([
      unreadable(&first, good.started_at + 1),
      unreadable(&first, good.started_at + 2),
      unreadable(&second, 5),
    ])
    .await
    .unwrap();
  assert_eq!(latest().await, [good]);
}

/// The chart shows the others.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn an_unreadable_scan_does_not_fail_the_history() {
  use database::bson::Document;
  init("disk_unreadable_history").await;
  db_client()
    .disk_scans
    .clone_with_type::<Document>()
    .insert_many([
      doc! { "server_id": "s1" },
      doc! { "server_id": "s1", "started_at": "today" },
      doc! {
        "server_id": "s1",
        "started_at": 1i64,
        "totals": { "bytes": "many" },
      },
      doc! {
        "server_id": "s1",
        "started_at": 2i64,
        "totals": { "bytes": 7i64 },
      },
    ])
    .await
    .unwrap();
  let points = store::history(None).await.unwrap();
  let points = points
    .iter()
    .map(|point| (point.started_at, point.bytes))
    .collect::<Vec<_>>();
  assert_eq!(points, [(2, 7)]);
}

/// The documents can be megabytes, and there is one for every scan
/// ever made.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn the_history_reads_no_document() {
  init("disk_history_plan").await;
  let scans = (0..300).map(|i| DiskScan {
    server_id: format!("s{}", i % 3),
    run_id: RUN.to_string(),
    started_at: i,
    error: (i % 5 == 0).then(|| String::from("failed")),
    totals: DiskTotals {
      bytes: i,
      ..Default::default()
    },
    ..Default::default()
  });
  db_client().disk_scans.insert_many(scans).await.unwrap();
  for (servers, keys) in
    [(None, 300), (Some(vec![String::from("s1")]), 100)]
  {
    let (filter, projection) = store::history_query(servers.clone());
    let explain = db_client()
      .db
      .run_command(doc! {
        "explain": {
          "find": "DiskScan",
          "filter": filter,
          "projection": projection,
        },
        "verbosity": "executionStats",
      })
      .await
      .unwrap();
    let stats = explain.get_document("executionStats").unwrap();
    assert_eq!(stats.get_i32("nReturned").unwrap(), keys);
    assert_eq!(
      stats.get_i32("totalDocsExamined").unwrap(),
      0,
      "{explain}"
    );
    let points = store::history(servers).await.unwrap();
    assert_eq!(points.len() as i32, keys * 4 / 5);
    assert!(points.is_sorted_by_key(|point| point.started_at));
    assert!(points.iter().all(|point| {
      point.bytes == point.started_at && point.run_id == RUN
    }));
  }
}

/// MongoDB stores no document over 16 MB.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_scan_which_cannot_be_stored_fails_its_update() {
  let (server, agent, good) = scanned_server("disk_too_large").await;
  agent.will(Answer::Ok(json!({
    "items": [{ "kind": "Volume", "id": "a".repeat(17_000_000) }],
  })));
  let update = run(scan_request(&server)).await.unwrap();
  let log = text(&update);
  assert!(!update.success);
  assert!(log.contains("Failed to store the scan"), "{log}");
  assert_eq!(latest().await, [good]);
  // The Cleanup page has the reason too.
  let [summary] = summaries().await.try_into().unwrap();
  assert_eq!(summary.bytes, Some(FOUND_BYTES));
  let error = summary.failed.unwrap().error;
  assert!(error.starts_with("Failed to store the scan: "), "{error}");
  assert!(error.len() < 500, "{error}");
}

/// Fields added later are missing in the scans stored before.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at TEGU_TEST_MONGO_URI"]
async fn a_scan_document_without_new_fields_loads() {
  use database::bson::Document;
  init("disk_old_document").await;
  let server = server("web-1").await;
  db_client()
    .disk_scans
    .clone_with_type::<Document>()
    .insert_one(doc! {
      "server_id": &server.id,
      "started_at": 5i64,
      "items": [{ "kind": "Volume", "id": "data" }],
      "removed_later": true,
    })
    .await
    .unwrap();
  let scan = latest().await.remove(0);
  assert_eq!(scan.items.len(), 1);
  assert_eq!(scan.totals.volumes.count, 1);
  assert_eq!(scan.disk, None);
  assert_eq!(scan.notes, Vec::<String>::new());
  assert_eq!(history(None).await[0].bytes, 0);
}

/// The UI reads the result from these lines: the test "the result of a
/// cleanup tells about all but the deleted" in
/// `ui/src/lib/disk.test.mjs` has the same ones.
#[test]
fn the_log_has_the_lines_the_ui_reads() {
  use DiskItemKind::*;
  let item = |kind, id: &str, bytes, tags: &[&str]| DiskItem {
    bytes,
    tags: tags.iter().map(ToString::to_string).collect(),
    ..serde_json::from_value(
      json!({ "kind": kind, "id": id, "name": id }),
    )
    .unwrap()
  };
  let scan = DiskScan {
    items: vec![
      item(Container, "a", 0, &[]),
      item(Image, "b", 1_200_000_000, &["b:1", "b:2"]),
      item(Volume, "c", 8_400_000, &[]),
      item(Volume, "d", 8_400_000, &[]),
      item(Volume, "e", 8_400_000, &[]),
      item(BuildCache, "build-cache", 1000, &[]),
    ],
    ..Default::default()
  };
  let res = serde_json::from_value(json!({
    "results": [
      { "kind": "Container", "id": "a", "outcome": "Deleted" },
      {
        "kind": "Image", "id": "b",
        "outcome": { "InUse": { "by": "x" } },
      },
      { "kind": "Volume", "id": "c", "outcome": "AlreadyGone" },
      {
        "kind": "Volume", "id": "d",
        "outcome": { "Failed": { "error": "Docker said (409): deleted" } },
      },
      { "kind": "BuildCache", "id": "build-cache", "outcome": "Deleted" },
    ],
    "free_before": 500_100_000_000i64,
    "free_after": 501_200_000_000i64,
  }))
  .unwrap();
  let (log, gone) = cleanup_log(&scan, &[0, 1, 2, 3, 4, 5], &res);
  assert_eq!(gone, [0, 2, 5]);
  assert_eq!(
    log.stdout.lines().collect::<Vec<_>>(),
    [
      "Container a (0): deleted",
      "Image b:1, b:2 (1 GB): kept, the container x uses it",
      "Volume c (8 MB): was already gone",
      "Volume d (8 MB): failed, Docker said (409): deleted",
      "Volume e (8 MB): unknown, the agent didn't report it. It may be deleted",
      "Build cache, also what was added since the scan (1 KB): deleted",
      "Free space before: 466 GB, after: 467 GB (1 GB more)",
    ]
  );
  assert_eq!(log.stderr, "Not deleted, or not known to be: 3 of 6");
}

/// The same table is in `ui/src/lib/disk.test.mjs`.
#[test]
fn sizes_read_as_on_the_pages() {
  for (bytes, text) in [
    (-1, "0"),
    (0, "0"),
    (1, "1 KB"),
    (1536, "2 KB"),
    (209_715_200, "200 MB"),
    // Never "1024 MB".
    (1_073_741_823, "1 GB"),
    // 2.5 GB
    (2_684_354_560, "3 GB"),
    (59_055_800_320, "55 GB"),
    // 1.25 TB
    (1_374_389_534_720, "1.3 TB"),
    (1_649_267_441_664, "1.5 TB"),
  ] {
    assert_eq!(format_bytes(bytes), text, "{bytes}");
  }
}

#[test]
fn the_free_space_tells_the_difference() {
  let gb = 1024 * 1024 * 1024;
  let text = |before, after| free_text(Some(before), Some(after));
  assert_eq!(
    text(655 * gb, 655 * gb + gb / 4),
    "Free space before: 655 GB, after: 655 GB (256 MB more)"
  );
  // Others write there too.
  assert_eq!(
    text(2 * gb, gb),
    "Free space before: 2 GB, after: 1 GB (1 GB less)"
  );
  assert_eq!(text(gb, gb), "Free space before: 1 GB, after: 1 GB");
  assert_eq!(
    free_text(None, Some(gb)),
    "Free space before: unknown, after: 1 GB"
  );
}

/// The scans of a server are found by the index, not by reading all.
#[test]
fn the_latest_scan_is_read_by_the_index() {
  assert!(crate::helpers::index_use::serves::<DiskScan>(
    &doc! { "server_id": "s", "error": null },
    &doc! { "started_at": -1 }
  ));
}
