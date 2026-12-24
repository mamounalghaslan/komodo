use std::{collections::HashMap, path::PathBuf, sync::OnceLock};

use komodo_client::entities::{
  ResourceTarget,
  alert::{Alert, AlertData, SeverityLevel},
  monitor_settings::{DiskLimits, MonitorSettings, disk_limits},
  optional_string,
  server::{Server, ServerState},
  stats::SingleDiskUsage,
};

use crate::{
  helpers::maintenance::is_in_maintenance,
  monitor::alert::{
    AlertBuffer, AlertChanges, OpenAlerts, offline, offline::Outages,
    open_new_alerts, resolve_alerts, update_alerts,
  },
  state::{CachedServerStatus, server_status_cache},
};

/// How far under its warning limit a disk has to be for its alert to
/// close, in percentage points: usage which moves around the limit
/// doesn't open and close alerts all the time.
const CLOSE_MARGIN: f64 = 5.0;

/// Server alert buffer instance
fn alert_buffer() -> &'static AlertBuffer {
  static BUFFER: OnceLock<AlertBuffer> = OnceLock::new();
  BUFFER.get_or_init(AlertBuffer::default)
}

pub async fn alert_servers(
  ts: i64,
  servers: HashMap<String, Server>,
  open_alerts: &OpenAlerts,
  outages: &Outages,
  settings: &MonitorSettings,
) {
  let mut changes = AlertChanges::default();

  for status in server_status_cache().get_values().await {
    let Some(server) = servers.get(&status.id) else {
      continue;
    };
    check_server(
      ts,
      server,
      &status,
      disk_limits(&server.config.disk_alerts, &settings.disk),
      open_alerts
        .disks
        .get(&ResourceTarget::Server(server.id.clone())),
      alert_buffer(),
      &mut changes,
    );
    offline::check_server(
      ts,
      server,
      &status,
      settings.alert_server_offline,
      open_alerts.offline.get(&server.id),
      outages,
      &mut changes,
    );
  }

  // Opened just as the server was deleted, which closed the others.
  for (server_id, alert) in &open_alerts.offline {
    if !servers.contains_key(server_id) {
      changes.close.push((offline::of_deleted(alert), true));
    }
  }

  tokio::join!(
    async {
      if open_new_alerts(&changes.open).await {
        outages.alerts_opened(&changes.open);
      }
    },
    update_alerts(&changes.update),
    resolve_alerts(&changes.close),
  );
}

/// What this poll does with the disk alerts of `server`, which
/// follows `limits` (`None`: its alerts are off).
fn check_server(
  ts: i64,
  server: &Server,
  status: &CachedServerStatus,
  limits: Option<DiskLimits>,
  open: Option<&HashMap<PathBuf, Alert>>,
  buffer: &AlertBuffer,
  changes: &mut AlertChanges,
) {
  let open_alerts = || open.into_iter().flatten();
  let disks = status
    .system_stats
    .as_ref()
    .map(|stats| stats.disks.as_slice());

  let Some(limits) = limits else {
    // Switched off by the admin, who needs no message about it.
    changes
      .close
      .extend(open_alerts().map(|(_, alert)| (alert.clone(), false)));
    buffer.reset_server(&server.id);
    return;
  };

  let Some(disks) = disks else {
    // The readings before and after an outage aren't two in a row.
    buffer.reset_server(&server.id);
    // No stats while the server is unreachable: its alerts stay open.
    // They only close when no stats are coming either.
    if status.state == ServerState::Disabled
      || !server.config.stats_monitoring
    {
      changes.close.extend(
        open_alerts().map(|(_, alert)| (alert.clone(), true)),
      );
    }
    return;
  };

  buffer.keep_only(&server.id, disks);

  let in_maintenance =
    is_in_maintenance(&server.config.maintenance_windows, ts);

  for disk in disks {
    let usage = usage_percent(disk.used_gb, disk.total_gb);
    let level = disk_level(usage, &limits);

    let Some(alert) = open.and_then(|open| open.get(&disk.mount))
    else {
      if level == SeverityLevel::Ok {
        buffer.reset(&server.id, &disk.mount);
      } else if !in_maintenance
        && buffer.ready_to_open(&server.id, &disk.mount)
      {
        changes.open.push(Alert {
          id: Default::default(),
          ts,
          resolved: false,
          resolved_ts: None,
          level,
          target: ResourceTarget::Server(server.id.clone()),
          data: disk_data(server, disk),
        });
      }
      continue;
    };

    // The alert holds the usage which gave it its level. The two only
    // disagree once the limits changed.
    let recorded = recorded_usage(alert)
      .map(|usage| disk_level(usage, &limits))
      .unwrap_or(alert.level);

    if level == SeverityLevel::Ok
      && (recorded == SeverityLevel::Ok
        || usage < limits.warning - CLOSE_MARGIN)
    {
      let mut alert = alert.clone();
      alert.level = SeverityLevel::Ok;
      alert.data = disk_data(server, disk);
      changes.close.push((alert, true));
      continue;
    }

    let escalates = alert.level < level;
    if escalates || recorded < level {
      if escalates && in_maintenance {
        continue;
      }
      let mut alert = alert.clone();
      alert.level = level;
      alert.data = disk_data(server, disk);
      changes.update.push((alert, escalates));
    } else if recorded < alert.level {
      // Not as bad under the new limits. The level doesn't go down
      // with the usage alone.
      let mut alert = alert.clone();
      alert.level = recorded;
      changes.update.push((alert, false));
    }
  }

  // Close the ones of disks no longer reported.
  for (mount, alert) in open_alerts() {
    if !disks.iter().any(|disk| disk.mount == *mount) {
      let mut alert = alert.clone();
      alert.level = SeverityLevel::Ok;
      changes.close.push((alert, true));
    }
  }
}

fn usage_percent(used_gb: f64, total_gb: f64) -> f64 {
  100.0 * used_gb / total_gb
}

fn disk_level(usage: f64, limits: &DiskLimits) -> SeverityLevel {
  if usage >= limits.critical {
    SeverityLevel::Critical
  } else if usage >= limits.warning {
    SeverityLevel::Warning
  } else {
    SeverityLevel::Ok
  }
}

/// The usage percentage in the alert.
fn recorded_usage(alert: &Alert) -> Option<f64> {
  match &alert.data {
    AlertData::ServerDisk {
      used_gb, total_gb, ..
    } => Some(usage_percent(*used_gb, *total_gb)),
    _ => None,
  }
}

fn disk_data(server: &Server, disk: &SingleDiskUsage) -> AlertData {
  AlertData::ServerDisk {
    id: server.id.clone(),
    name: server.name.clone(),
    region: optional_string(&server.config.region),
    path: disk.mount.clone(),
    total_gb: disk.total_gb,
    used_gb: disk.used_gb,
  }
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::{
    MaintenanceScheduleType, MaintenanceWindow,
    monitor_settings::DiskAlertRule, server::PeripheryInformation,
    stats::SystemStats,
  };

  use crate::monitor::alert::SendAlerts;

  use super::*;

  const TS: i64 = 1_700_000_000_000;

  fn server(rule: DiskAlertRule) -> Server {
    let mut server = Server {
      id: String::from("server-1"),
      name: String::from("web-1"),
      ..Default::default()
    };
    server.config.disk_alerts = rule;
    server
  }

  fn custom(warning: f64, critical: f64) -> DiskAlertRule {
    DiskAlertRule::Custom(DiskLimits { warning, critical })
  }

  /// A reached server with everything but its disk in trouble: CPU
  /// and memory at 99%, another version, Docker unreachable.
  fn status(disks: &[(&str, f64)]) -> CachedServerStatus {
    CachedServerStatus {
      id: String::from("server-1"),
      state: ServerState::Ok,
      periphery_info: Some(PeripheryInformation {
        version: String::from("1.0.0"),
        ..Default::default()
      }),
      system_stats: Some(SystemStats {
        cpu_perc: 99.0,
        mem_used_gb: 99.0,
        mem_total_gb: 100.0,
        disks: disks
          .iter()
          .map(|(mount, usage)| SingleDiskUsage {
            mount: PathBuf::from(mount),
            used_gb: *usage,
            total_gb: 100.0,
            file_system: Default::default(),
          })
          .collect(),
        ..Default::default()
      }),
      docker: None,
      err: Some(mogh_error::Serror {
        error: String::from("failed to list the containers"),
        trace: Vec::new(),
      }),
      ..Default::default()
    }
  }

  fn poll(
    server: &Server,
    status: &CachedServerStatus,
    open: Option<&Alert>,
    buffer: &AlertBuffer,
  ) -> AlertChanges {
    let open = open.map(|alert| {
      let AlertData::ServerDisk { path, .. } = &alert.data else {
        panic!("expected ServerDisk");
      };
      HashMap::from([(path.clone(), alert.clone())])
    });
    let mut changes = AlertChanges::default();
    check_server(
      TS,
      server,
      status,
      disk_limits(&server.config.disk_alerts, &DiskLimits::default()),
      open.as_ref(),
      buffer,
      &mut changes,
    );
    changes
  }

  /// The alert open for `/data`, given its level at `usage`.
  fn open_alert(level: SeverityLevel, usage: f64) -> Alert {
    let status = status(&[("/data", usage)]);
    Alert {
      id: String::from("alert-1"),
      level,
      target: ResourceTarget::Server(String::from("server-1")),
      data: disk_data(
        &server(DiskAlertRule::Global),
        &status.system_stats.unwrap().disks[0],
      ),
      ..Default::default()
    }
  }

  /// What becomes of the open alert at `usage`: its level (`None`:
  /// closed) and whether that is sent, or `None` for no change.
  fn next(
    rule: DiskAlertRule,
    alert: &Alert,
    usage: f64,
  ) -> Option<(Option<SeverityLevel>, SendAlerts)> {
    let mut changes = poll(
      &server(rule),
      &status(&[("/data", usage)]),
      Some(alert),
      &AlertBuffer::default(),
    );
    assert!(changes.open.is_empty());
    match (changes.update.pop(), changes.close.pop()) {
      (None, None) => None,
      (Some((alert, send)), None) => Some((Some(alert.level), send)),
      (None, Some((_, send))) => Some((None, send)),
      _ => panic!("both updated and closed"),
    }
  }

  use SeverityLevel::{Critical, Warning};

  #[test]
  fn only_disk_alerts_open() {
    let server = server(DiskAlertRule::Global);
    let buffer = AlertBuffer::default();
    let status = status(&[("/", 40.0), ("/data", 80.0)]);
    // A single poll over the limit isn't enough.
    assert!(poll(&server, &status, None, &buffer).open.is_empty());
    let changes = poll(&server, &status, None, &buffer);
    assert!(changes.update.is_empty() && changes.close.is_empty());
    let [alert] = changes.open.as_slice() else {
      panic!("expected one alert, got {:?}", changes.open);
    };
    assert_eq!(alert.level, Warning);
    let AlertData::ServerDisk { path, name, .. } = &alert.data else {
      panic!("expected ServerDisk, got {:?}", alert.data);
    };
    assert_eq!(
      (path.to_str(), name.as_str()),
      (Some("/data"), "web-1")
    );
  }

  /// Two readings over the limit with an outage between them can be two
  /// short peaks, hours apart.
  #[test]
  fn an_outage_starts_the_count_again() {
    let server = server(DiskAlertRule::Global);
    let buffer = AlertBuffer::default();
    let over = status(&[("/data", 80.0)]);
    let offline = CachedServerStatus {
      state: ServerState::NotOk,
      system_stats: None,
      ..status(&[])
    };
    for status in [&over, &offline, &over] {
      assert!(poll(&server, status, None, &buffer).open.is_empty());
    }
    assert_eq!(poll(&server, &over, None, &buffer).open.len(), 1);
  }

  /// The same for a disk which one reading doesn't have.
  #[test]
  fn a_missing_disk_starts_its_count_again() {
    let server = server(DiskAlertRule::Global);
    let buffer = AlertBuffer::default();
    let opened = |disks: &[(&str, f64)]| {
      poll(&server, &status(disks), None, &buffer).open.len()
    };
    assert_eq!(opened(&[("/", 80.0), ("/data", 80.0)]), 0);
    // The other disk goes on counting.
    assert_eq!(opened(&[("/", 80.0)]), 1);
    assert_eq!(opened(&[("/data", 80.0)]), 0);
    assert_eq!(opened(&[("/data", 80.0)]), 1);
  }

  #[test]
  fn each_server_follows_its_rule() {
    let opened = |rule, usage| {
      let server = server(rule);
      let buffer = AlertBuffer::default();
      let status = status(&[("/data", usage)]);
      poll(&server, &status, None, &buffer);
      poll(&server, &status, None, &buffer)
        .open
        .pop()
        .map(|alert| alert.level)
    };
    assert_eq!(opened(DiskAlertRule::Global, 74.0), None);
    assert_eq!(opened(DiskAlertRule::Global, 75.0), Some(Warning));
    assert_eq!(opened(DiskAlertRule::Global, 95.0), Some(Critical));
    assert_eq!(opened(custom(90.0, 97.0), 89.0), None);
    assert_eq!(opened(custom(50.0, 60.0), 60.0), Some(Critical));
    assert_eq!(opened(DiskAlertRule::Off, 100.0), None);
  }

  #[test]
  fn alerts_close_under_the_margin() {
    let alert = open_alert(Warning, 76.0);
    let next = |usage| next(DiskAlertRule::Global, &alert, usage);
    assert_eq!(next(76.0), None);
    assert_eq!(next(74.0), None);
    assert_eq!(next(70.0), None);
    assert_eq!(next(69.9), Some((None, true)));
  }

  /// The level goes up with the usage, but not down with it.
  #[test]
  fn alerts_only_escalate_with_the_usage() {
    let warning = open_alert(Warning, 76.0);
    assert_eq!(
      next(DiskAlertRule::Global, &warning, 96.0),
      Some((Some(Critical), true))
    );
    let critical = open_alert(Critical, 96.0);
    assert_eq!(next(DiskAlertRule::Global, &critical, 80.0), None);
    assert_eq!(next(DiskAlertRule::Global, &critical, 72.0), None);
  }

  #[test]
  fn turning_a_rule_off_closes_its_alerts() {
    let alert = open_alert(Critical, 96.0);
    // Whatever the usage is now.
    for usage in [99.0, 72.0, 10.0] {
      assert_eq!(
        next(DiskAlertRule::Off, &alert, usage),
        Some((None, false))
      );
    }
    // Also while the server is offline.
    let offline = CachedServerStatus {
      state: ServerState::NotOk,
      system_stats: None,
      ..status(&[])
    };
    let buffer = AlertBuffer::default();
    let close = |rule, status: &CachedServerStatus| {
      poll(&server(rule), status, Some(&alert), &buffer)
        .close
        .len()
    };
    assert_eq!(close(DiskAlertRule::Off, &offline), 1);
    // Which closes nothing by itself, unlike a disabled server.
    assert_eq!(close(DiskAlertRule::Global, &offline), 0);
    let disabled = CachedServerStatus {
      state: ServerState::Disabled,
      ..offline
    };
    assert_eq!(close(DiskAlertRule::Global, &disabled), 1);
  }

  /// A change of the limits applies to the open alerts.
  #[test]
  fn changed_limits_relevel_open_alerts() {
    // Raised: the usage is now fine, or only worth a warning.
    let critical = open_alert(Critical, 96.0);
    assert_eq!(
      next(custom(97.0, 99.0), &critical, 96.0),
      Some((None, true))
    );
    assert_eq!(
      next(custom(80.0, 98.0), &critical, 96.0),
      Some((Some(Warning), false))
    );
    // Lowered.
    let warning = open_alert(Warning, 85.0);
    assert_eq!(
      next(custom(60.0, 80.0), &warning, 85.0),
      Some((Some(Critical), true))
    );
    // The margin counts from the new limit, and the change is made
    // once.
    let mut changes = poll(
      &server(custom(90.0, 97.0)),
      &status(&[("/data", 91.0)]),
      Some(&warning),
      &AlertBuffer::default(),
    );
    let (warning, send) = changes.update.pop().unwrap();
    assert!(!send);
    assert_eq!(next(custom(90.0, 97.0), &warning, 91.0), None);
    assert_eq!(next(custom(90.0, 97.0), &warning, 86.0), None);
    assert_eq!(
      next(custom(90.0, 97.0), &warning, 84.0),
      Some((None, true))
    );
  }

  #[test]
  fn maintenance_holds_back_new_alerts_only() {
    let mut server = server(DiskAlertRule::Global);
    server.config.maintenance_windows = vec![MaintenanceWindow {
      name: String::from("always"),
      description: String::new(),
      schedule_type: MaintenanceScheduleType::Daily,
      day_of_week: String::new(),
      date: String::new(),
      hour: 0,
      minute: 0,
      duration_minutes: 24 * 60,
      timezone: String::from("UTC"),
      enabled: true,
    }];
    let buffer = AlertBuffer::default();
    let full = status(&[("/data", 96.0)]);
    for _ in 0..3 {
      assert!(poll(&server, &full, None, &buffer).open.is_empty());
    }
    let alert = open_alert(Warning, 80.0);
    let changes = poll(&server, &full, Some(&alert), &buffer);
    assert!(changes.update.is_empty() && changes.close.is_empty());
    let empty = status(&[("/data", 10.0)]);
    let changes = poll(&server, &empty, Some(&alert), &buffer);
    assert_eq!(changes.close.len(), 1);
  }

  #[test]
  fn alerts_of_disks_which_are_gone_close() {
    let changes = poll(
      &server(DiskAlertRule::Global),
      &status(&[("/", 40.0)]),
      Some(&open_alert(Warning, 80.0)),
      &AlertBuffer::default(),
    );
    assert_eq!(changes.close.len(), 1);
  }
}
