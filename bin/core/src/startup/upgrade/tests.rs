use std::{collections::HashMap, time::Instant};

use super::*;
use crate::helpers::{
  index_use::{insert_unwritable, live_database},
  update::read_update,
};

const COMPARED: [&str; 6] = [
  "Alert",
  "Alerter",
  "OnboardingKey",
  "Server",
  "Stats",
  "User",
];

/// How long a claim lasts which nobody keeps alive.
const CLAIM_LASTS: Duration = Duration::from_millis(600);

/// A temporary directory, removed on drop.
struct TestDir(PathBuf);

impl TestDir {
  fn new(name: &str) -> TestDir {
    let path = std::env::temp_dir().join(format!(
      "komodo_core_upgrade_test_{}_{name}",
      std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TestDir(path)
  }
}

impl Drop for TestDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

fn at(time: &str) -> Timestamp {
  time.parse().unwrap()
}

/// An empty database as Core opens it, with its backups folder.
async fn database(name: &str) -> (database::Client, TestDir) {
  crate::encryption::init_test_keys();
  let db = live_database(&format!("upgrade_{name}")).await;
  let db = database::Client::from_database(db).await.unwrap();
  (db, TestDir::new(name))
}

fn upgrade<'a>(
  db: &'a database::Client,
  backups_folder: &'a Path,
) -> Upgrade<'a> {
  Upgrade {
    db,
    backups_folder,
    timezone: TimeZone::UTC,
    now: at("2027-01-05T12:00:00Z"),
    config_secrets: || {
      Ok(HashMap::from([("CONFIG".into(), "c0nf1g".into())]))
    },
    claim: Claim::new(db.upgrades.clone(), CLAIM_LASTS),
  }
}

/// The names in the backups folder.
fn folders(dir: &TestDir) -> Vec<String> {
  let mut names = std::fs::read_dir(&dir.0)
    .unwrap()
    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
    .collect::<Vec<_>>();
  names.sort();
  names
}

async fn insert(
  db: &database::Client,
  collection: &str,
  document: Document,
) {
  db.db
    .collection(collection)
    .insert_one(document)
    .await
    .unwrap();
}

/// Every document of every collection which has any.
async fn contents(
  db: &database::Client,
) -> HashMap<String, Vec<Document>> {
  let mut contents = HashMap::new();
  for name in db.db.list_collection_names().await.unwrap() {
    let documents: Vec<Document> = db
      .db
      .collection(&name)
      .find(doc! {})
      .sort(doc! { "_id": 1 })
      .await
      .unwrap()
      .try_collect()
      .await
      .unwrap();
    if !documents.is_empty() {
      contents.insert(name, documents);
    }
  }
  contents
}

async fn named(
  db: &database::Client,
  collection: &str,
  name: &str,
) -> Document {
  db.db
    .collection::<Document>(collection)
    .find_one(doc! { "name": name })
    .await
    .unwrap()
    .unwrap()
}

/// The text of the one summary.
async fn summary(db: &database::Client) -> String {
  let mut updates = contents(db).await.remove("Update").unwrap();
  updates.retain(|update| {
    update.get_str("operation") == Ok("UpgradeDatabase")
  });
  assert_eq!(updates.len(), 1);
  let update = updates.remove(0);
  // Encrypted as every other.
  assert!(!format!("{update:?}").contains("backed up"));
  let update = read_update(update).await.unwrap();
  assert!(update.success);
  assert_eq!(update.status, UpdateStatus::Complete);
  update.logs[0].stdout.clone()
}

fn procedure(
  name: &str,
  execution: &str,
  schedule: &str,
) -> Document {
  doc! {
    "name": name,
    "config": {
      "stages": [{
        "name": "Stage 1",
        "enabled": true,
        "executions": [{
          "execution": { "type": execution, "params": {} },
          "enabled": true,
        }],
      }],
      "schedule_format": "English",
      "schedule": schedule,
      "schedule_enabled": true,
      "schedule_timezone": "",
    },
  }
}

/// The value of a secret Variable as 2.4 stored it.
fn sealed_variable(name: &str, value: &str) -> String {
  let field = database::encryption::FieldId {
    entity: "Variable",
    path: "value",
  };
  encryption::seal(value, field, name).unwrap()
}

/// The address of the alert destination, and whether it is encrypted.
async fn address(
  db: &database::Client,
  name: &str,
) -> (String, bool) {
  let alerter = named(db, "Alerter", name).await;
  let stored = endpoint_url(&alerter).unwrap();
  let id = alerter.get_object_id("_id").unwrap().to_hex();
  let url = encryption::open(stored, ALERTER_ENDPOINT_URL, &id);
  (
    url.unwrap().to_string(),
    database::encryption::is_sealed(stored),
  )
}

/// A 2.4 database with something for every step.
async fn fill(db: &database::Client) {
  let server = |name: &str, send: bool, warning: f64, critical| {
    doc! {
      "name": name,
      "config": {
        "address": "https://server:8120",
        "send_disk_alerts": send,
        "send_cpu_alerts": true,
        "disk_warning": warning,
        "disk_critical": critical,
      },
      "info": { "public_key": format!("key-{name}") },
    }
  };
  for server in [
    server("defaults", true, 75.0, 95.0),
    server("off", false, 75.0, 95.0),
    server("own", true, 80.0, 90.0),
    server("swapped", true, 95.0, 75.0),
  ] {
    insert(db, "Server", server).await;
  }
  let mut template = server("blueprint", true, 80.0, 90.0);
  template.insert("template", true);
  template.insert("tags", vec!["tag-id"]);
  insert(db, "Server", template).await;
  for variable in [
    doc! { "name": "HOST", "value": "hooks.example.com", "is_secret": false },
    doc! { "name": "TOKEN", "value": sealed_variable("TOKEN", "t0k3n"), "is_secret": true },
  ] {
    insert(db, "Variable", variable).await;
  }
  for user in [
    doc! {
      "username": "boss", "enabled": true,
      "admin": true, "super_admin": true,
      "config": { "type": "Local", "data": { "password": "hash" } },
    },
    doc! {
      "username": "github", "enabled": true,
      "admin": true, "super_admin": true,
      "config": { "type": "External", "data": { "provider_id": "github" } },
    },
    doc! {
      "username": "bot", "enabled": true,
      "admin": true, "super_admin": true,
      "config": { "type": "Service", "data": { "description": "" } },
    },
    doc! {
      "username": "ci", "enabled": true, "admin": false,
      "config": { "type": "Workload", "data": { "issuer_id": "", "rule_id": "" } },
    },
    doc! {
      "username": "colleague", "enabled": true, "admin": true,
      "config": { "type": "Local", "data": { "password": "hash" } },
    },
    doc! {
      "username": "left", "enabled": false, "admin": true,
      "config": { "type": "Local", "data": { "password": "hash" } },
    },
  ] {
    insert(db, "User", user).await;
  }
  let mut rotate = procedure(
    "Rotate Server Keys",
    "RotateAllServerKeys",
    "Every day at 06:00",
  );
  rotate
    .get_document_mut("config")
    .unwrap()
    .insert("schedule_enabled", false);
  let mut unscheduled = procedure("By hand", "RunBuild", "");
  unscheduled.insert("description", "never on a schedule");
  for procedure in [
    rotate,
    unscheduled,
    procedure(
      "Backup Core Database",
      "BackupCoreDatabase",
      "Every day at 02:30",
    ),
    procedure(
      "Global Auto Update",
      "GlobalAutoUpdate",
      "Every day at 03:00",
    ),
  ] {
    insert(db, "Procedure", procedure).await;
  }
  for (name, schedule, at_startup) in [
    ("Report", "Every Monday at 09:00", false),
    ("Backup Core Database", "Every day at 04:00", false),
    ("Warm up", "", true),
    ("Manual", "", false),
  ] {
    insert(
      db,
      "Action",
      doc! { "name": name, "config": {
        "schedule": schedule,
        "schedule_enabled": true,
        "run_at_startup": at_startup,
      } },
    )
    .await;
  }
  for (name, enabled, kinds, resources) in [
    ("all", true, vec![], vec![]),
    ("builds", true, vec!["BuildFailed"], vec![]),
    (
      "disks",
      true,
      vec!["BuildFailed", "ServerDisk"],
      vec!["Server"],
    ),
    ("mixed", true, vec![], vec!["Server", "Stack"]),
    ("off", false, vec![], vec!["Stack"]),
    ("off builds", false, vec!["BuildFailed"], vec![]),
    (
      "offline",
      true,
      vec!["ServerCpu", "ServerUnreachable"],
      vec![],
    ),
    ("stacks", true, vec![], vec!["Stack"]),
  ] {
    let targets = resources
      .iter()
      .map(|kind| doc! { "type": *kind, "id": "1" })
      .collect::<Vec<_>>();
    insert(
      db,
      "Alerter",
      doc! { "name": name, "config": {
        "enabled": enabled,
        "endpoint": { "type": "Slack", "params": { "url": "https://slack" } },
        "alert_types": kinds,
        "resources": targets,
        "except_resources": [
          { "type": "Build", "id": "2" },
          { "type": "Server", "id": "3" },
        ],
      } },
    )
    .await;
  }
  for (name, url) in [
    ("refers", "https://[[HOST]]/[[TOKEN]]"),
    ("refers to config", "https://hooks/[[CONFIG]]"),
    ("refers to nothing", "https://[[HOST]]/p4th/[[GONE]]"),
  ] {
    insert(
      db,
      "Alerter",
      doc! {
        "name": name,
        "template": name == "refers",
        "tags": ["tag-id"],
        "config": {
          "enabled": false,
          "endpoint": { "type": "Slack", "params": { "url": url } },
          "alert_types": [],
          "resources": [],
          "except_resources": [],
        },
      },
    )
    .await;
  }
  for (kind, resolved) in [
    ("ServerDisk", false),
    ("ServerCpu", false),
    ("StackStateChange", false),
    ("ServerUnreachable", false),
    ("ServerCpu", true),
  ] {
    insert(
      db,
      "Alert",
      doc! {
        "ts": 1_700_000_000_000i64,
        "resolved": resolved,
        "resolved_ts": resolved.then_some(1_700_000_000_001i64),
        "data": { "type": kind, "data": { "name": "own" } },
      },
    )
    .await;
  }
  for (name, enabled) in [("first", true), ("", true), ("old", false)]
  {
    insert(
      db,
      "OnboardingKey",
      doc! {
        "public_key": format!("public-{name}"),
        "name": name,
        "enabled": enabled,
        "expires": 0i64,
      },
    )
    .await;
  }
  insert(
    db,
    "Update",
    doc! {
      "operation": "DeployStack",
      "start_ts": 1_700_000_000_000i64,
      "status": "Complete",
      "success": true,
      "operator": "someone",
      "target": { "type": "Stack", "id": "1" },
      "logs": [{ "stage": "Deploy", "stdout": "text" }],
    },
  )
  .await;
  for ts in 0..3i64 {
    insert(db, "Stats", doc! { "ts": ts, "sid": "1" }).await;
  }
  for collection in ["Stack", "Build", "Deployment", "Repo", "Tag"] {
    insert(
      db,
      collection,
      doc! { "name": "kept", "config": { "schedule": "x" } },
    )
    .await;
  }
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn servers_get_their_disk_rule() {
  let (db, dir) = database("servers").await;
  fill(&db).await;
  // Edited after an upgrade which was interrupted.
  insert(
    &db,
    "Server",
    doc! { "name": "edited", "config": {
      "send_disk_alerts": false,
      "disk_alerts": { "type": "Global" },
    } },
  )
  .await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  for (name, expected) in [
    ("defaults", DiskAlertRule::Global),
    ("off", DiskAlertRule::Off),
    ("edited", DiskAlertRule::Global),
    (
      "own",
      DiskAlertRule::Custom(DiskLimits {
        warning: 80.0,
        critical: 90.0,
      }),
    ),
    (
      "swapped",
      DiskAlertRule::Custom(DiskLimits {
        warning: 74.0,
        critical: 75.0,
      }),
    ),
  ] {
    let server = named(&db, "Server", name).await;
    let config = server.get_document("config").unwrap();
    assert_eq!(
      config.get("disk_alerts"),
      Some(&to_bson(&expected).unwrap()),
      "{name}"
    );
    // The old settings stay.
    assert!(config.contains_key("send_disk_alerts"), "{name}");
  }
  // As the monitoring reads it.
  let typed = db
    .servers
    .find_one(doc! { "name": "own" })
    .await
    .unwrap()
    .unwrap();
  assert!(matches!(
    typed.config.disk_alerts,
    DiskAlertRule::Custom(_)
  ));
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn jobs_take_over_from_the_procedures() {
  let (db, dir) = database("jobs").await;
  fill(&db).await;
  // The disk limits an admin set stay.
  insert(
    &db,
    "MonitorSettings",
    doc! {
      "_id": MONITOR_SETTINGS_ID,
      "disk": { "warning": 60.0, "critical": 80.0 },
    },
  )
  .await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  let settings = db
    .settings
    .find_one(doc! { "_id": MONITOR_SETTINGS_ID })
    .await
    .unwrap()
    .unwrap();
  let job = |enabled, time: &str| JobSettings {
    enabled,
    time: time.to_string(),
  };
  assert_eq!(settings.rotate_server_keys, job(false, "06:00"));
  assert_eq!(settings.backup_database, job(true, "02:30"));
  assert_eq!(settings.disk.warning, 60.0);
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn alerters_are_limited_to_servers() {
  let (db, dir) = database("alerters").await;
  fill(&db).await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  let server = |id: &str| doc! { "type": "Server", "id": id };
  for (name, enabled, resources) in [
    ("all", true, vec![]),
    ("builds", false, vec![]),
    ("disks", true, vec![server("1")]),
    ("mixed", true, vec![server("1")]),
    ("off", false, vec![]),
    ("off builds", false, vec![]),
    ("offline", true, vec![]),
    ("stacks", false, vec![]),
  ] {
    let alerter = named(&db, "Alerter", name).await;
    let config = alerter.get_document("config").unwrap();
    assert_eq!(config.get_bool("enabled"), Ok(enabled), "{name}");
    assert_eq!(
      config.get("resources"),
      Some(&Bson::from(resources)),
      "{name}"
    );
    assert_eq!(
      config.get("except_resources"),
      Some(&Bson::from(vec![server("3")])),
      "{name}"
    );
    let url = config
      .get_document("endpoint")
      .and_then(|endpoint| endpoint.get_document("params"))
      .and_then(|params| params.get_str("url"));
    assert_eq!(url, Ok("https://slack"));
  }
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn addresses_get_the_values_they_refer_to() {
  let (db, dir) = database("addresses").await;
  fill(&db).await;
  // As Core stores it at every start, before the upgrade.
  let stored = named(&db, "Alerter", "refers").await;
  let id = stored.get_object_id("_id").unwrap();
  let url = encryption::seal(
    endpoint_url(&stored).unwrap(),
    ALERTER_ENDPOINT_URL,
    &id.to_hex(),
  )
  .unwrap();
  let alerters = db.db.collection::<Document>("Alerter");
  alerters
    .update_one(
      doc! { "_id": id },
      doc! { "$set": { "config.endpoint.params.url": url } },
    )
    .await
    .unwrap();
  // Encrypted with a key which is gone.
  let lost = "enc:v1:0000000000000000:AAAA";
  insert(
    &db,
    "Alerter",
    doc! { "name": "lost", "config": {
      "enabled": false,
      "endpoint": { "type": "Slack", "params": { "url": lost } },
    } },
  )
  .await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();

  let url = |url: &str, sealed| (url.to_string(), sealed);
  assert_eq!(
    address(&db, "refers").await,
    url("https://hooks.example.com/t0k3n", true)
  );
  assert_eq!(
    address(&db, "refers to config").await,
    url("https://hooks/c0nf1g", true)
  );
  // Nothing of it is filled in.
  assert_eq!(
    address(&db, "refers to nothing").await,
    url("https://[[HOST]]/p4th/[[GONE]]", false)
  );
  let alerter = named(&db, "Alerter", "lost").await;
  assert_eq!(endpoint_url(&alerter), Some(lost));

  // Neither the summary nor what is kept for it holds a value or an
  // address.
  let mut texts = summary(&db).await;
  texts.push_str(&format!("{:?}", contents(&db).await["Upgrade"]));
  for value in ["t0k3n", "c0nf1g", "hooks", "p4th", "[["] {
    assert!(!texts.contains(value), "{value}: {texts}");
  }
  db.db.drop().await.unwrap();
}

/// Without a reference the config files aren't read again.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn config_secrets_are_read_only_when_needed() {
  let (db, dir) = database("config_secrets").await;
  fill(&db).await;
  let mut failing = upgrade(&db, &dir.0);
  failing.config_secrets = || Err(anyhow!("no such file"));
  let e = failing.run(&STEPS).await.unwrap_err();
  assert!(format!("{e:#}").contains("no such file"), "{e:#}");
  // Nothing was converted yet, so the next start does it.
  assert_eq!(
    address(&db, "refers to config").await.0,
    "https://hooks/[[CONFIG]]"
  );
  db.db
    .collection::<Document>("Alerter")
    .delete_many(doc! { "name": { "$regex": "^refers" } })
    .await
    .unwrap();
  failing.run(&STEPS).await.unwrap();
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn open_alerts_and_onboarding_keys_are_closed() {
  let (db, dir) = database("closed").await;
  fill(&db).await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  let now = at("2027-01-05T12:00:00Z").as_millisecond();
  let contents = contents(&db).await;
  let alerts = contents["Alert"]
    .iter()
    .map(|alert| {
      (
        alert.get_bool("resolved").unwrap(),
        alert.get_i64("resolved_ts").ok(),
      )
    })
    .collect::<Vec<_>>();
  assert_eq!(
    alerts,
    [
      (false, None),
      (true, Some(now)),
      (true, Some(now)),
      (true, Some(now)),
      (true, Some(1_700_000_000_001)),
    ]
  );
  assert_eq!(contents["OnboardingKey"].len(), 3);
  for key in &contents["OnboardingKey"] {
    assert_eq!(key.get_bool("enabled"), Ok(false));
  }
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn the_summary_names_what_changed() {
  let (db, dir) = database("summary").await;
  fill(&db).await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  let backup = dir.0.join(BACKUP_NAME);
  let expected = format!(
    "\
The database as it was before is backed up in: {}
Disk alerts with the global limits: defaults
Disk alerts off: off
Disk alerts with limits of their own: own (80 / 90 %)
Disk alerts with other limits than before, which weren't valid: swapped (from 95 / 75 % to 74 / 75 %)
Rotating the server keys is off.
Backing up the database daily at 02:30.
Alert destinations switched off, as they were only for alerts or resources Komodo no longer has: builds, stacks
Alert destinations now limited to their servers: mixed
Alert destinations which are off and have no server left to be limited to: once switched on, they are for every server: off, stacks
Alert destinations whose address now holds the values of the Variables and secrets it referred to: refers, refers to config
Alert destinations which can't be reached, as their address refers to a Variable or secret Komodo couldn't read: set their address again: refers to nothing
Open alerts marked resolved, as Komodo no longer checks for them: ServerCpu, StackStateChange
Open alerts about offline servers marked resolved. A server which is still offline gets a new one after 3 minutes.
Keys for adding servers switched off (connected servers stay connected): (without a name), first
Server templates, which Komodo no longer shows or connects to (they are kept in the database, set 'template' to false there to get one back): blueprint
Alert destinations which were templates, and are now like every other: refers
Procedures which no longer run by themselves: Global Auto Update
Actions which no longer run by themselves: Backup Core Database, Report, Warm up
Accounts which can log in: boss
Accounts which can log in once they have a password, set with 'core set-password <username>' (logins through GitHub, Google and OIDC are gone): github
Accounts which can't log in any more (they are kept in the database): colleague
Service users, which can't be used any more (they are kept in the database): bot, ci
",
    backup.display()
  );
  assert_eq!(summary(&db).await, expected);
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn nothing_else_changes() {
  let (db, dir) = database("nothing_else").await;
  fill(&db).await;
  let before = contents(&db).await;
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  let mut after = contents(&db).await;

  // The backup has all of it, with the stats.
  for (collection, documents) in &before {
    assert!(!documents.is_empty());
    let file = format!("{BACKUP_NAME}/{collection}.gz");
    assert!(dir.0.join(&file).is_file(), "{file}");
  }
  assert!(!dir.0.join("Stats.gz").exists());

  // What was added.
  assert_eq!(after.remove("Upgrade").unwrap().len(), STEPS.len());
  after.remove("MonitorSettings").unwrap();
  let updates = after.get_mut("Update").unwrap();
  assert_eq!(
    updates.pop().unwrap().get_str("operation"),
    Ok("UpgradeDatabase")
  );
  assert_eq!(before.len(), after.len());

  // A template only gets the rule, for whoever brings it back.
  let template = |contents: &HashMap<String, Vec<Document>>| {
    contents["Server"]
      .iter()
      .find(|server| server.get_str("name") == Ok("blueprint"))
      .unwrap()
      .clone()
  };
  let mut expected = template(&before);
  let rule = DiskAlertRule::Custom(DiskLimits {
    warning: 80.0,
    critical: 90.0,
  });
  expected
    .get_document_mut("config")
    .unwrap()
    .insert("disk_alerts", to_bson(&rule).unwrap());
  assert_eq!(template(&after), expected);

  // What was converted, without the fields which were.
  let strip = |collection: &str, document: &Document| {
    let mut document = document.clone();
    let converted: &[&str] = match collection {
      "Server" => &["disk_alerts"],
      "Alerter" => &["enabled", "resources", "except_resources"],
      _ => &[],
    };
    for field in converted {
      document.get_document_mut("config").unwrap().remove(field);
    }
    let converted_address = ["refers", "refers to config"]
      .contains(&document.get_str("name").unwrap_or_default());
    match collection {
      "Alerter" if converted_address => {
        let config = document.get_document_mut("config").unwrap();
        let endpoint = config.get_document_mut("endpoint").unwrap();
        let params = endpoint.get_document_mut("params").unwrap();
        assert!(params.remove("url").is_some());
      }
      "Alert" => {
        document.remove("resolved");
        document.remove("resolved_ts");
      }
      "OnboardingKey" => {
        document.remove("enabled");
      }
      _ => {}
    }
    document
  };
  for (collection, before) in &before {
    let after = &after[collection];
    assert_eq!(before.len(), after.len(), "{collection}");
    for (before, after) in before.iter().zip(after) {
      assert_eq!(
        strip(collection, before),
        strip(collection, after),
        "{collection}"
      );
    }
  }
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn running_twice_changes_nothing() {
  let (db, dir) = database("twice").await;
  fill(&db).await;
  let upgrade = upgrade(&db, &dir.0);
  upgrade.run(&STEPS).await.unwrap();
  let after = contents(&db).await;
  upgrade.run(&STEPS).await.unwrap();
  assert_eq!(contents(&db).await, after);

  // Core stopped after each step was finished, but before it was
  // recorded: every one runs again, to the same result.
  db.upgrades
    .update_many(
      doc! { "_id": { "$ne": Step::Backup.id() } },
      doc! { "$unset": { "ts": "" } },
    )
    .await
    .unwrap();
  upgrade.run(&STEPS).await.unwrap();
  let mut again = contents(&db).await;
  let without_ts = |records: Vec<Document>| {
    records
      .into_iter()
      .map(|mut record| {
        assert!(record.remove("ts").is_some());
        record
      })
      .collect::<Vec<_>>()
  };
  let mut after = after;
  assert_eq!(
    without_ts(again.remove("Upgrade").unwrap()),
    without_ts(after.remove("Upgrade").unwrap())
  );
  assert_eq!(again, after);
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn an_interrupted_upgrade_continues() {
  let (whole, whole_dir) = database("whole").await;
  let (db, dir) = database("interrupted").await;
  fill(&whole).await;
  fill(&db).await;
  upgrade(&whole, &whole_dir.0).run(&STEPS).await.unwrap();

  // Stopped half way through the alerters: this one can't be
  // written.
  db.db
    .run_command(doc! {
      "collMod": "Alerter",
      "validator": { "$or": [
        { "name": { "$ne": "mixed" } },
        { "config.resources": { "$size": 2 } },
      ] },
    })
    .await
    .unwrap();
  let e = upgrade(&db, &dir.0).run(&STEPS).await.unwrap_err();
  assert!(e.to_string().contains("3.0.0/alerters"), "{e:#}");
  let enabled = async |name: &str| {
    let alerter = named(&db, "Alerter", name).await;
    alerter
      .get_document("config")
      .unwrap()
      .get_bool("enabled")
      .unwrap()
  };
  assert!(!enabled("builds").await);
  assert!(enabled("stacks").await);
  let done = db
    .upgrades
    .count_documents(doc! { "ts": { "$exists": true } })
    .await
    .unwrap();
  assert_eq!(done, 3);

  db.db
    .run_command(doc! { "collMod": "Alerter", "validator": {} })
    .await
    .unwrap();
  // A backup now would hold a half converted database.
  let backup =
    std::fs::read(dir.0.join(BACKUP_NAME).join("Server.gz")).unwrap();
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  assert_eq!(
    std::fs::read(dir.0.join(BACKUP_NAME).join("Server.gz")).unwrap(),
    backup
  );
  assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);

  // The same as in one go, and so is the summary.
  let text = |text: String, dir: &TestDir| {
    text.replace(&dir.0.display().to_string(), "")
  };
  assert_eq!(
    text(summary(&db).await, &dir),
    text(summary(&whole).await, &whole_dir)
  );
  let without_ids = |mut contents: HashMap<_, Vec<Document>>| {
    COMPARED.map(|collection| {
      let mut documents = contents.remove(collection).unwrap();
      for document in &mut documents {
        // The address is encrypted for the `_id`, each time anew.
        document.remove("_id");
        if let Some(Bson::Document(config)) =
          document.get_mut("config")
        {
          config.remove("endpoint");
        }
      }
      documents
    })
  };
  assert_eq!(
    without_ids(contents(&db).await),
    without_ids(contents(&whole).await)
  );
  for name in ["refers", "refers to config", "refers to nothing"] {
    assert_eq!(address(&db, name).await, address(&whole, name).await);
  }
  whole.db.drop().await.unwrap();
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn a_backup_that_fails_stops_the_upgrade() {
  let (db, dir) = database("backup_fails").await;
  fill(&db).await;
  let before = contents(&db).await;
  let file = dir.0.join("file");
  std::fs::write(&file, "").unwrap();
  for folder in [
    dir.0.join("missing"),
    file,
    // Can't be written to, not even by the root of a container.
    PathBuf::from("/sys"),
  ] {
    let e = upgrade(&db, &folder).run(&STEPS).await.unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains(&format!("{folder:?}")), "{e}");
    assert!(e.contains("KOMODO_BACKUPS_FOLDER"), "{e}");
    assert_eq!(contents(&db).await, before);
  }
  assert!(!dir.0.join("missing").exists());
  // The next start tries again.
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  assert!(dir.0.join(BACKUP_NAME).join("COMPLETE").is_file());
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn a_backup_missing_a_document_stops_the_upgrade() {
  let (db, dir) = database("backup_skips").await;
  fill(&db).await;
  insert_unwritable(&db.db, "Tag").await;
  let e = upgrade(&db, &dir.0).run(&STEPS).await.unwrap_err();
  let e = format!("{e:#}");
  assert!(e.contains("[Tag]: 1 document can't"), "{e}");
  assert!(folders(&dir).is_empty());
  // Also the claim is given back.
  assert_eq!(db.upgrades.count_documents(doc! {}).await.unwrap(), 0);
  let server = named(&db, "Server", "own").await;
  let config = server.get_document("config").unwrap();
  assert!(!config.contains_key("disk_alerts"));
  db.db.drop().await.unwrap();
}

#[tokio::test]
async fn only_unfinished_backups_are_removed() {
  let dir = TestDir::new("folders");
  let unfinished = dir.0.join(format!("{UNFINISHED_BACKUP_NAME}1"));
  let finish = async || {
    std::fs::create_dir(&unfinished).unwrap();
    std::fs::write(unfinished.join("COMPLETE"), "new").unwrap();
    let folder = finish_backup(&dir.0, &unfinished).await.unwrap();
    let marker = std::fs::read_to_string(folder.join("COMPLETE"));
    assert_eq!(marker.unwrap(), "new");
    folder.file_name().unwrap().to_str().unwrap().to_string()
  };
  assert_eq!(finish().await, "before-3.0.0");
  // Neither a backup nor anything else with the name is replaced.
  let first = dir.0.join("before-3.0.0/COMPLETE");
  std::fs::write(&first, "old").unwrap();
  std::fs::write(dir.0.join("before-3.0.0-2"), "a file").unwrap();
  std::fs::create_dir(dir.0.join("before-3.0.0-3")).unwrap();
  assert_eq!(finish().await, "before-3.0.0-3");

  std::fs::create_dir(&unfinished).unwrap();
  std::fs::write(unfinished.join("Server.gz"), "").unwrap();
  std::fs::create_dir(dir.0.join("2026-12-01_01-00-00")).unwrap();
  remove_unfinished_backups(&dir.0).await.unwrap();
  assert_eq!(
    folders(&dir),
    [
      "2026-12-01_01-00-00",
      "before-3.0.0",
      "before-3.0.0-2",
      "before-3.0.0-3",
    ]
  );
  assert_eq!(std::fs::read_to_string(&first).unwrap(), "old");
}

/// Two Cores started together: one upgrades, the other waits for it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn two_cores_upgrade_once() {
  let (db, dir) = database("two_cores").await;
  fill(&db).await;
  // Enough for the backup to take longer than a claim lasts which
  // nobody keeps alive.
  let stats = (0..60_000i64)
    .map(|ts| doc! { "ts": ts, "sid": ObjectId::new().to_hex() })
    .collect::<Vec<_>>();
  db.db.collection("Stats").insert_many(stats).await.unwrap();
  let lost_after = Duration::from_millis(300);
  let start = || {
    let mut upgrade = upgrade(&db, &dir.0);
    upgrade.claim = Claim::new(db.upgrades.clone(), lost_after);
    upgrade
  };
  let (first, second) = (start(), start());
  let started = Instant::now();
  let (a, b) = tokio::join!(first.run(&STEPS), second.run(&STEPS));
  a.unwrap();
  b.unwrap();
  assert!(started.elapsed() > lost_after);
  assert_eq!(folders(&dir), [BACKUP_NAME]);
  let marker = dir.0.join(BACKUP_NAME).join("COMPLETE");
  let marker = std::fs::read_to_string(marker).unwrap();
  assert!(marker.contains("Stats 60003\n"), "{marker}");
  assert!(marker.contains("Server 5\n"), "{marker}");
  // One summary, and no claim left.
  summary(&db).await;
  let records = contents(&db).await.remove("Upgrade").unwrap();
  assert_eq!(records.len(), STEPS.len());
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn the_claim_of_a_crashed_core_runs_out() {
  let (db, dir) = database("crashed").await;
  fill(&db).await;
  // Stopped while it wrote the backup.
  let crashed = upgrade(&db, &dir.0);
  drop(crashed.claim.take().await.unwrap());
  let left = dir.0.join(format!("{UNFINISHED_BACKUP_NAME}1"));
  std::fs::create_dir(&left).unwrap();
  std::fs::write(left.join("STARTED"), "").unwrap();

  let started = Instant::now();
  upgrade(&db, &dir.0).run(&STEPS).await.unwrap();
  assert!(started.elapsed() >= CLAIM_LASTS);
  assert_eq!(folders(&dir), [BACKUP_NAME]);
  let records = contents(&db).await.remove("Upgrade").unwrap();
  assert_eq!(records.len(), STEPS.len());
  db.db.drop().await.unwrap();
}

/// A Core which hung for so long that another one took over.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn a_core_which_lost_the_claim_changes_nothing() {
  let (db, dir) = database("lost_claim").await;
  fill(&db).await;
  let hung = upgrade(&db, &dir.0);
  drop(hung.claim.take().await.unwrap());
  let other = upgrade(&db, &dir.0);
  let _kept = other.claim.take().await.unwrap();

  let without_records = async || {
    let mut contents = contents(&db).await;
    contents.remove("Upgrade");
    contents
  };
  let before = without_records().await;
  let lost = |res: anyhow::Result<()>| {
    let e = format!("{:#}", res.unwrap_err());
    assert!(e.contains("Another Core took over"), "{e}");
  };
  lost(hung.run_claimed(&STEPS).await);
  // Also when it hung in the middle of a step.
  lost(hung.backup().await);
  lost(hung.server_rules().await);
  lost(hung.jobs().await);
  lost(hung.alerters().await);
  lost(hung.alert_addresses().await);
  lost(hung.open_alerts().await);
  lost(hung.onboarding_keys().await);
  lost(hung.summary().await);
  assert_eq!(without_records().await, before);
  assert!(folders(&dir).is_empty());
  // Nor does it take the claim away from the other one.
  hung.claim.release().await;
  other.claim.hold().await.unwrap();
  db.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn a_new_database_is_only_recorded() {
  let (db, dir) = database("new").await;
  // Not even the backups folder has to be there.
  let missing = dir.0.join("missing");
  upgrade(&db, &missing).run(&STEPS).await.unwrap();
  let contents = contents(&db).await;
  assert_eq!(contents.keys().collect::<Vec<_>>(), ["Upgrade"]);
  assert_eq!(contents["Upgrade"].len(), STEPS.len());
  assert!(!missing.exists());

  // What is added from then on is no 2.4 data.
  insert(
    &db,
    "OnboardingKey",
    doc! { "public_key": "new", "enabled": true },
  )
  .await;
  insert(&db, "User", doc! { "username": "admin" }).await;
  upgrade(&db, &missing).run(&STEPS).await.unwrap();
  let key = db.onboarding_keys.find_one(doc! {}).await.unwrap();
  assert!(key.unwrap().enabled);
  db.db.drop().await.unwrap();
}

/// Core opens the database without touching the collections it no
/// longer has a type for, and creates none of them.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn old_collections_are_not_touched() {
  let old = ["Tag", "Variable"];
  let db = live_database("upgrade_old_collections").await;
  database::Client::from_database(db.clone()).await.unwrap();
  let created = db.list_collection_names().await.unwrap();
  assert!(!old.iter().any(|old| created.iter().any(|c| c == old)));

  let mut before = Vec::new();
  for name in old {
    let collection = db.collection::<Document>(name);
    let index = database::mungos::mongodb::IndexModel::builder()
      .keys(doc! { "value": 1 })
      .build();
    collection.create_index(index).await.unwrap();
    before.push(collection.list_index_names().await.unwrap());
  }
  database::Client::from_database(db.clone()).await.unwrap();
  for (name, before) in old.iter().zip(before) {
    let collection = db.collection::<Document>(name);
    assert_eq!(collection.list_index_names().await.unwrap(), before);
  }
  db.drop().await.unwrap();
}

#[test]
fn limits_3_0_refuses_are_converted() {
  let custom = |warning, critical| {
    DiskAlertRule::Custom(DiskLimits { warning, critical })
  };
  let read = |warning: Bson, critical: Bson| {
    let (rule, old) = disk_rule(&doc! {
      "disk_warning": warning, "disk_critical": critical,
    });
    (rule, old.is_some())
  };
  for (warning, critical, rule, changed) in [
    (75.0, 95.0, DiskAlertRule::Global, false),
    (80.0, 95.0, custom(80.0, 95.0), false),
    (80.0, 101.0, custom(80.0, 100.0), true),
    (150.0, 200.0, custom(99.0, 100.0), true),
    (90.0, 90.0, custom(89.0, 90.0), true),
    (95.0, 75.0, custom(74.0, 75.0), true),
    (0.0, 95.0, DiskAlertRule::Global, true),
    (-1.0, 95.0, DiskAlertRule::Global, true),
    (2.0, 1.0, DiskAlertRule::Global, true),
    (f64::NAN, 95.0, DiskAlertRule::Global, true),
    (75.0, f64::NAN, DiskAlertRule::Global, true),
  ] {
    assert_eq!(
      read(warning.into(), critical.into()),
      (rule, changed),
      "{warning} / {critical}"
    );
  }
  // Numbers as other tools store them, and no number.
  assert_eq!(
    read(Bson::Int32(80), Bson::Int64(90)),
    (custom(80.0, 90.0), false)
  );
  assert_eq!(
    read("80".into(), Bson::Int64(90)),
    (DiskAlertRule::Global, true)
  );
  // The defaults of 2.4.
  assert_eq!(disk_rule(&doc! {}), (DiskAlertRule::Global, None));
}

#[test]
fn daily_schedules_give_their_time() {
  for (format, schedule, expected) in [
    ("English", "Every day at 06:00", Some("06:00")),
    ("English", "Every day at 01:00", Some("01:00")),
    ("English", "every day at 4:30 pm", Some("16:30")),
    ("English", "at 10:00 am", Some("10:00")),
    ("English", "Run every day", Some("00:00")),
    // The default format.
    ("", "Every day at 06:00", Some("06:00")),
    ("Cron", "0 30 2 * * *", Some("02:30")),
    ("Cron", "0 5 23 ? * ?", Some("23:05")),
    ("Cron", "00  00  7  */1  *  *", Some("07:00")),
    ("English", "Every 2 days at 06:00", None),
    ("English", "every Monday at 06:00", None),
    ("English", "2pm and 6pm", None),
    ("English", "every 15 minutes", None),
    ("English", "nonsense", None),
    ("Cron", "30 0 6 * * *", None),
    ("Cron", "0 0 6 * * MON", None),
    ("Cron", "0 0 6 1 * *", None),
    ("Cron", "0 0 */6 * * *", None),
    ("Cron", "0 0 6,18 * * *", None),
    ("Cron", "0 0 25 * * *", None),
    ("Cron", "0 6 * * *", None),
    ("Cron", "Every day at 06:00", None),
  ] {
    assert_eq!(
      daily_time(format, schedule).as_deref(),
      expected,
      "{format} {schedule}"
    );
  }
}

#[test]
fn a_job_keeps_its_moment_in_another_time_zone() {
  let default = MonitorSettings::default().rotate_server_keys;
  let berlin = named_timezone("Europe/Berlin").unwrap();
  let settings = |schedule: &str, zone: &str, now| {
    let config = doc! {
      "schedule_format": "Cron",
      "schedule": schedule,
      "schedule_timezone": zone,
    };
    let (job, remark) =
      job_settings(&config, default.clone(), &berlin, at(now));
    assert_eq!(job.enabled, !schedule.is_empty());
    (job.time, remark)
  };
  let winter = "2027-01-05T12:00:00Z";
  let summer = "2027-07-05T12:00:00Z";
  let two = "0 0 2 * * *";
  assert_eq!(settings(two, "", winter), ("02:00".into(), "".into()));
  // The same offset: nothing to say.
  assert_eq!(
    settings(two, "Europe/Paris", winter),
    ("02:00".into(), "".into())
  );
  let (time, remark) = settings(two, "Asia/Tokyo", winter);
  assert_eq!(time, "18:00");
  assert!(remark.contains("02:00 Asia/Tokyo"), "{remark}");
  assert_eq!(settings(two, "Asia/Tokyo", summer).0, "19:00");
  assert_eq!(settings(two, "Asia/Kolkata", winter).0, "21:30");
  assert_eq!(settings(two, "America/New_York", winter).0, "08:00");
  let (time, remark) = settings(two, "Not/AZone", winter);
  assert_eq!(time, "06:00");
  assert!(remark.contains("Not/AZone"), "{remark}");
  let (time, remark) = settings("0 0 2 * * MON", "", winter);
  assert_eq!(time, "06:00");
  assert!(remark.contains("0 0 2 * * MON"), "{remark}");
  let (time, remark) = settings("", "", winter);
  assert_eq!(time, "06:00");
  assert!(remark.contains("no schedule"), "{remark}");
}

#[test]
fn other_executions_of_a_job_are_noticed() {
  let config = |execution: &str| {
    let procedure = procedure("", execution, "");
    procedure.get_document("config").unwrap().clone()
  };
  let backup = BACKUP_DATABASE.execution;
  assert!(!runs_more_than(&config(backup), backup));
  assert!(!runs_more_than(&config("Sleep"), backup));
  assert!(!runs_more_than(&doc! {}, backup));
  assert!(runs_more_than(&config("RunAction"), backup));
}
