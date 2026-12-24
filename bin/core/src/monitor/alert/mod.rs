use std::{
  collections::{HashMap, HashSet},
  path::{Path, PathBuf},
  str::FromStr,
  sync::{Mutex, OnceLock},
};

use anyhow::Context;
use database::mongo_indexed::Indexed;
use database::mungos::{
  bulk_update::{self, BulkUpdate},
  find::find_collect,
  mongodb::bson::{doc, oid::ObjectId, to_bson},
};
use komodo_client::entities::{
  ResourceTarget,
  alert::{Alert, AlertData, SeverityLevel},
  komodo_timestamp,
  server::Server,
  stats::SingleDiskUsage,
};

use database::utils::check_bulk_write_result;

use crate::{
  alert::send_alerts,
  helpers::query::get_monitor_settings,
  resource,
  state::{db_client, server_status_cache},
};

use self::offline::Outages;

mod job;
mod offline;
mod reason;
mod server;

pub use job::job_finished;
pub use offline::server_deleted;

/// Opens, updates and resolves the alerts of the Servers: their disks,
/// and that they are offline. Called after each poll, once the status
/// cache is updated. The alerts of the jobs are opened after their runs
/// ([job_finished]), and only closed here when they are switched off.
///
/// The rules are read each time, so that a changed one applies from
/// the next poll. Without them, or the open alerts, this poll changes
/// nothing.
pub async fn check_alerts(ts: i64) {
  // First, as it needs no database: no answer may be missed.
  let statuses = server_status_cache().get_values().await;
  outages().track(ts, statuses.iter().map(AsRef::as_ref));

  let read = tokio::try_join!(
    get_all_servers_map(),
    get_open_alerts(),
    get_monitor_settings(),
  );
  match read {
    Ok((servers, open_alerts, settings)) => {
      server::alert_servers(
        ts,
        servers,
        &open_alerts,
        outages(),
        &settings,
      )
      .await;
      if !settings.alert_job_failed {
        // Switched off by the admin, who needs no message about it.
        let jobs = open_alerts.jobs.into_iter();
        resolve_alerts(
          &jobs.map(|alert| (alert, false)).collect::<Vec<_>>(),
        )
        .await;
      }
    }
    Err(e) => error!("Failed to check the alerts | {e:#}"),
  }
}

/// The outages of the Servers.
fn outages() -> &'static Outages {
  static OUTAGES: OnceLock<Outages> = OnceLock::new();
  OUTAGES.get_or_init(Outages::default)
}

/// What a poll does with the alerts of the Servers.
#[derive(Default)]
struct AlertChanges {
  /// New ones, all sent.
  open: Vec<Alert>,
  /// Open ones with a new level or usage.
  update: Vec<(Alert, SendAlerts)>,
  close: Vec<(Alert, SendAlerts)>,
}

async fn get_all_servers_map()
-> anyhow::Result<HashMap<String, Server>> {
  let servers =
    resource::list_all_resources::<Server>(None, None, None)
      .await
      .context("failed to get servers from db (in alert_servers)")?;

  Ok(
    servers
      .into_iter()
      .map(|server| (server.id.clone(), server))
      .collect(),
  )
}

/// Alert buffer to prevent immediate alerts on transient issues:
/// the disks seen over their limit once, by Server id and mount.
#[derive(Default)]
struct AlertBuffer {
  seen: Mutex<HashSet<(String, PathBuf)>>,
}

impl AlertBuffer {
  /// Whether the alert of the disk should be opened: at the second
  /// call in a row.
  fn ready_to_open(&self, server_id: &str, mount: &Path) -> bool {
    let key = (server_id.to_string(), mount.to_path_buf());
    let mut seen = self.seen.lock().unwrap();
    if seen.remove(&key) {
      true
    } else {
      seen.insert(key);
      false
    }
  }

  /// [AlertBuffer::reset] for all disks of the Server.
  fn reset_server(&self, server_id: &str) {
    self.seen.lock().unwrap().retain(|(id, _)| id != server_id);
  }

  /// [AlertBuffer::reset] for the disks of the Server which aren't in
  /// this reading.
  fn keep_only(&self, server_id: &str, disks: &[SingleDiskUsage]) {
    self.seen.lock().unwrap().retain(|(id, mount)| {
      id != server_id || disks.iter().any(|disk| disk.mount == *mount)
    });
  }

  /// The disk isn't over its limit: the next time counts as the first.
  fn reset(&self, server_id: &str, mount: &Path) {
    let key = (server_id.to_string(), mount.to_path_buf());
    self.seen.lock().unwrap().remove(&key);
  }
}

/// Whether the alert should be sent to Alerters,
/// in addition to being recorded in the database.
type SendAlerts = bool;

/// The unresolved disk alerts, by Server and mount path.
type OpenDiskAlerts =
  HashMap<ResourceTarget, HashMap<PathBuf, Alert>>;

/// The unresolved alerts, of the kinds Komodo opens.
#[derive(Default)]
struct OpenAlerts {
  disks: OpenDiskAlerts,
  /// Of offline Servers, by Server id.
  offline: HashMap<String, Alert>,
  jobs: Vec<Alert>,
}

async fn get_open_alerts() -> anyhow::Result<OpenAlerts> {
  let alerts = find_collect(
    &db_client().alerts,
    doc! {
      "resolved": false,
      "data.type": {
        "$in": ["ServerDisk", "ServerUnreachable", "JobFailed"]
      },
    },
    None,
  )
  .await
  .context("failed to get open alerts from db")?;

  let mut open = OpenAlerts::default();
  for alert in alerts {
    match &alert.data {
      AlertData::ServerDisk { path, .. } => {
        open
          .disks
          .entry(alert.target.clone())
          .or_default()
          .insert(path.to_owned(), alert);
      }
      AlertData::ServerUnreachable { id, .. } => {
        open.offline.insert(id.clone(), alert);
      }
      AlertData::JobFailed { .. } => open.jobs.push(alert),
      _ => {}
    }
  }
  Ok(open)
}

/// Whether they were stored. If not, the next poll tries again.
async fn open_new_alerts(alerts: &[Alert]) -> bool {
  if alerts.is_empty() {
    return true;
  }

  let db = db_client();

  let open = || async {
    let ids = db
      .alerts
      .insert_many(alerts)
      .await?
      .inserted_ids
      .into_values()
      .filter_map(|id| id.as_object_id())
      .collect::<Vec<_>>();
    anyhow::Ok(ids)
  };

  let ids_to_send = match open().await {
    Ok(ids) => ids,
    Err(e) => {
      error!("failed to open alerts on db | {e:?}");
      return false;
    }
  };

  let alerts = match find_collect(
    &db.alerts,
    doc! { "_id": { "$in": ids_to_send } },
    None,
  )
  .await
  {
    Ok(alerts) => alerts,
    Err(e) => {
      error!("failed to pull created alerts from mongo | {e:?}");
      return true;
    }
  };

  send_alerts(&alerts).await;
  true
}

async fn update_alerts(alerts: &[(Alert, SendAlerts)]) {
  if alerts.is_empty() {
    return;
  }

  let open = || async {
    let updates = alerts
      .iter()
      .map(|(alert, _)| alert_update(alert))
      .filter_map(|update| match update {
        Ok(update) => Some(update),
        Err(e) => {
          warn!("failed to generate bulk update for alert | {e:#}");
          None
        }
      })
      .collect::<Vec<_>>();

    let res = bulk_update::bulk_update(
      &db_client().db,
      Alert::default_collection_name(),
      &updates,
      false,
    )
    .await
    .context("failed to bulk update alerts")?;
    // The command succeeds with the refused updates listed in its
    // reply, which the driver returns as a success.
    check_bulk_write_result(&res)
      .context("failed to update some alerts")?;

    anyhow::Ok(())
  };

  let alerts = alerts
    .iter()
    .filter(|(_, send)| *send)
    .map(|(alert, _)| alert)
    .cloned()
    .collect::<Vec<_>>();

  let (res, _) = tokio::join!(open(), send_alerts(&alerts));

  if let Err(e) = res {
    error!("failed to update alerts on db | {e:#}");
  }
}

/// The update of an open alert on a tick: its data and level, which
/// are all a tick changes. Not the whole alert, whose `_id` some
/// backends refuse to `$set`, even to the same value.
fn alert_update(alert: &Alert) -> anyhow::Result<BulkUpdate> {
  Ok(BulkUpdate {
    query: doc! {
      "_id": ObjectId::from_str(&alert.id)
        .context("failed to convert alert id to ObjectId")?
    },
    update: doc! {
      "$set": {
        "data": to_bson(&alert.data)
          .context("failed to convert alert data to bson")?,
        "level": to_bson(&alert.level)
          .context("failed to convert alert level to bson")?,
      }
    },
  })
}

async fn resolve_alerts(alerts: &[(Alert, SendAlerts)]) {
  if alerts.is_empty() {
    return;
  }

  let close = || async move {
    let alert_ids = alerts
      .iter()
      .map(|(alert, _)| {
        ObjectId::from_str(&alert.id)
          .context("failed to convert alert id to ObjectId")
      })
      .collect::<anyhow::Result<Vec<_>>>()?;

    db_client()
      .alerts
      .update_many(
        doc! { "_id": { "$in": &alert_ids } },
        doc! {
          "$set": {
            "resolved": true,
            "resolved_ts": komodo_timestamp()
          }
        },
      )
      .await
      // Not resolved, so not notified: the next tick tries again.
      .context("failed to resolve alerts on db")?;

    let ts = komodo_timestamp();

    let closed = alerts
      .iter()
      .filter(|(_, send)| *send)
      .map(|(alert, _)| {
        let mut alert = alert.clone();

        alert.resolved = true;
        alert.resolved_ts = Some(ts);
        alert.level = SeverityLevel::Ok;

        alert
      })
      .collect::<Vec<_>>();

    send_alerts(&closed).await;

    anyhow::Ok(())
  };

  if let Err(e) = close().await {
    error!("failed to resolve alerts | {e:#?}");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// On a real MongoDB: the tick's update applies, and a statement
  /// the server refuses comes back in the reply of a command which
  /// succeeds, which the check reports.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn refused_alert_updates_are_reported_on_mongodb() {
    let db =
      crate::helpers::index_use::live_database("alert_updates").await;
    let client =
      database::Client::from_database(db.clone()).await.unwrap();
    let mut alert = Alert {
      level: SeverityLevel::Warning,
      data: AlertData::None {},
      ..Default::default()
    };
    alert.id = client
      .alerts
      .insert_one(&alert)
      .await
      .unwrap()
      .inserted_id
      .as_object_id()
      .unwrap()
      .to_hex();
    let id = ObjectId::from_str(&alert.id).unwrap();
    alert.level = SeverityLevel::Critical;
    let res = bulk_update::bulk_update(
      &db,
      Alert::default_collection_name(),
      &[alert_update(&alert).unwrap()],
      false,
    )
    .await
    .unwrap();
    check_bulk_write_result(&res).unwrap();
    let stored =
      client.alerts.find_one(doc! { "_id": id }).await.unwrap();
    assert_eq!(stored.unwrap().level, SeverityLevel::Critical);

    let refused = BulkUpdate {
      query: doc! { "_id": id },
      update: doc! { "$set": { "_id": ObjectId::new() } },
    };
    let res = bulk_update::bulk_update(
      &db,
      Alert::default_collection_name(),
      &[refused],
      false,
    )
    .await
    .unwrap();
    assert!(check_bulk_write_result(&res).is_err(), "{res}");
    db.drop().await.unwrap();
  }

  /// A tick sets what it changes of an open alert: never its `_id`.
  #[test]
  fn alert_updates_set_the_data_and_level_only() {
    let alert = Alert {
      id: ObjectId::new().to_hex(),
      level: SeverityLevel::Critical,
      data: AlertData::None {},
      ..Default::default()
    };
    let update = alert_update(&alert).unwrap();
    assert_eq!(
      update.query,
      doc! { "_id": ObjectId::from_str(&alert.id).unwrap() }
    );
    let set = update.update.get_document("$set").unwrap();
    assert_eq!(set.keys().collect::<Vec<_>>(), ["data", "level"]);
    assert!(alert_update(&Alert::default()).is_err());
  }

  /// The rules as an admin changes them, on a real MongoDB: refused
  /// ones change nothing, others apply from the next poll.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn rule_changes_apply_at_the_next_poll() {
    use database::{
      MONITOR_SETTINGS_ID, mungos::mongodb::bson::Document,
    };
    use komodo_client::{
      api::write::{UpdateDiskLimits, UpdateServer},
      entities::{
        Operation,
        monitor_settings::{DiskAlertRule, DiskLimits},
        server::{PartialServerConfig, ServerState},
        stats::{SingleDiskUsage, SystemStats},
        user::User,
      },
    };
    use mogh_resolver::Resolve;

    use crate::{
      api::write::WriteArgs,
      state::{CachedServerStatus, server_status_cache},
    };

    crate::encryption::init_test_keys();
    let db =
      crate::state::init_test_db_client("disk_alert_rules").await;
    let args = WriteArgs {
      user: User {
        id: ObjectId::new().to_hex(),
        ..Default::default()
      },
    };
    let set_limits = async |warning, critical| {
      UpdateDiskLimits { warning, critical }.resolve(&args).await
    };
    let count = async |filter: Document| {
      db.alerts.count_documents(filter).await.unwrap()
    };
    let settings = db.settings.clone_with_type::<Document>();

    // As 2.4 stored it.
    let id = ObjectId::new();
    db.servers
      .clone_with_type::<Document>()
      .insert_one(doc! {
        "_id": id,
        "name": "web-1",
        "info": {},
        "config": {
          "enabled": false,
          "send_cpu_alerts": true,
          "cpu_warning": 90.0,
          "send_disk_alerts": true,
          "disk_warning": 75.0,
          "disk_critical": 95.0,
        },
      })
      .await
      .unwrap();
    // Two polls with the disk 80% full.
    let polls = async || {
      for _ in 0..2 {
        let status = CachedServerStatus {
          id: id.to_hex(),
          state: ServerState::Ok,
          system_stats: Some(SystemStats {
            cpu_perc: 99.0,
            mem_used_gb: 99.0,
            mem_total_gb: 100.0,
            disks: vec![SingleDiskUsage {
              mount: PathBuf::from("/data"),
              used_gb: 80.0,
              total_gb: 100.0,
              file_system: Default::default(),
            }],
            ..Default::default()
          }),
          ..Default::default()
        };
        server_status_cache()
          .insert(id.to_hex(), status.into())
          .await;
        check_alerts(komodo_timestamp()).await;
      }
    };

    // No document yet: the defaults.
    polls().await;
    let open = db.alerts.find_one(doc! {}).await.unwrap().unwrap();
    assert_eq!(count(doc! {}).await, 1);
    assert_eq!(open.level, SeverityLevel::Warning);
    assert!(matches!(open.data, AlertData::ServerDisk { .. }));

    // Refused limits store nothing.
    for (warning, critical) in
      [(95.0, 75.0), (0.0, 95.0), (75.0, 101.0), (f64::NAN, 95.0)]
    {
      let e = set_limits(warning, critical).await.unwrap_err();
      assert_eq!(e.status, mogh_error::StatusCode::BAD_REQUEST);
    }
    assert_eq!(settings.count_documents(doc! {}).await.unwrap(), 0);

    // The job settings stay as they are.
    let job = doc! { "enabled": false, "time": "03:30" };
    settings
      .insert_one(doc! {
        "_id": MONITOR_SETTINGS_ID,
        "backup_database": &job,
      })
      .await
      .unwrap();
    let updated = set_limits(60.0, 78.0).await.unwrap();
    assert_eq!(updated.disk.critical, 78.0);
    assert_eq!(updated.backup_database.time, "03:30");
    let stored = settings.find_one(doc! {}).await.unwrap().unwrap();
    assert_eq!(stored.get_document("backup_database").unwrap(), &job);
    // The same limits again are no change.
    set_limits(60.0, 78.0).await.unwrap();
    assert_eq!(
      db.updates
        .count_documents(doc! {
          "operation": Operation::UpdateMonitorSettings.to_string(),
        })
        .await
        .unwrap(),
      1
    );
    polls().await;
    assert_eq!(
      count(doc! { "resolved": false, "level": "CRITICAL" }).await,
      1
    );

    // The server gets a rule of its own.
    let set_rule = async |rule| {
      UpdateServer {
        id: id.to_hex(),
        config: PartialServerConfig {
          disk_alerts: Some(rule),
          ..Default::default()
        },
      }
      .resolve(&args)
      .await
      .map_err(crate::helpers::status::marked_status)
    };
    let e = set_rule(DiskAlertRule::Custom(DiskLimits {
      warning: 95.0,
      critical: 75.0,
    }))
    .await
    .unwrap_err();
    assert_eq!(e.status, mogh_error::StatusCode::BAD_REQUEST);
    let own = DiskAlertRule::Custom(DiskLimits {
      warning: 79.0,
      critical: 90.0,
    });
    let server = set_rule(own.clone()).await.unwrap();
    assert_eq!(server.config.disk_alerts, own);
    polls().await;
    assert_eq!(
      count(doc! { "resolved": false, "level": "WARNING" }).await,
      1
    );

    // Off: resolved, not deleted, and none opens.
    let server = set_rule(DiskAlertRule::Off).await.unwrap();
    assert_eq!(server.config.disk_alerts, DiskAlertRule::Off);
    polls().await;
    assert_eq!(count(doc! {}).await, 1);
    let alert = db.alerts.find_one(doc! {}).await.unwrap().unwrap();
    assert!(alert.resolved && alert.resolved_ts.is_some());

    // The fields of 2.4 are still in the document, for the upgrade.
    let stored = db
      .servers
      .clone_with_type::<Document>()
      .find_one(doc! { "_id": id })
      .await
      .unwrap()
      .unwrap();
    let config = stored.get_document("config").unwrap();
    assert_eq!(config.get_f64("disk_warning").unwrap(), 75.0);
    db.db.drop().await.unwrap();
  }
}
