use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use super::I64;

/// The settings of the monitor itself: the disk limits every server
/// follows unless it has a rule of its own, which other alerts there
/// are, and the fixed daily jobs.
///
/// Stored as a single document. Each part has its default when the
/// document, or the part, is missing.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct MonitorSettings {
  /// The disk limits of every server whose rule is `Global`.
  #[serde(default)]
  pub disk: DiskLimits,

  /// Whether there is an alert when a server is offline. Each server
  /// can be left out. Default: true
  #[serde(default = "default_alert")]
  pub alert_server_offline: bool,

  /// Whether there is an alert when a daily job fails. Default: true
  #[serde(default = "default_alert")]
  pub alert_job_failed: bool,

  /// Rotates the keys of the servers. Default: on, at `06:00`.
  #[serde(default = "default_rotate_server_keys")]
  pub rotate_server_keys: JobSettings,

  /// Backs up the database. Default: on, at `01:00`.
  #[serde(default = "default_backup_database")]
  pub backup_database: JobSettings,
}

fn default_alert() -> bool {
  true
}

fn default_rotate_server_keys() -> JobSettings {
  JobSettings {
    enabled: true,
    time: String::from("06:00"),
  }
}

fn default_backup_database() -> JobSettings {
  JobSettings {
    enabled: true,
    time: String::from("01:00"),
  }
}

impl Default for MonitorSettings {
  fn default() -> Self {
    Self {
      disk: Default::default(),
      alert_server_offline: default_alert(),
      alert_job_failed: default_alert(),
      rotate_server_keys: default_rotate_server_keys(),
      backup_database: default_backup_database(),
    }
  }
}

/// The disk usage, in percent, from which a disk alert opens.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct DiskLimits {
  /// Usage percentage which opens a WARNING alert. Default: 75
  pub warning: f64,
  /// Usage percentage which makes it CRITICAL. Default: 95
  pub critical: f64,
}

impl Default for DiskLimits {
  fn default() -> Self {
    Self {
      warning: 75.0,
      critical: 95.0,
    }
  }
}

impl DiskLimits {
  /// Whether the limits can be used: both above 0 and at most 100,
  /// the warning below the critical one. The error says what is
  /// wrong with them.
  pub fn validate(&self) -> Result<(), String> {
    let DiskLimits { warning, critical } = self;
    for (name, limit) in
      [("warning", warning), ("critical", critical)]
    {
      // Not in the range for NaN either.
      if !(*limit > 0.0 && *limit <= 100.0) {
        return Err(format!(
          "The {name} disk limit must be above 0 and at most 100, got {limit}"
        ));
      }
    }
    if warning >= critical {
      return Err(format!(
        "The warning disk limit ({warning}) must be below the critical one ({critical})"
      ));
    }
    Ok(())
  }
}

/// Which disk limits a server follows.
#[typeshare]
#[derive(
  Serialize, Deserialize, Debug, Clone, Default, PartialEq,
)]
#[serde(tag = "type", content = "params")]
pub enum DiskAlertRule {
  /// The limits of the [MonitorSettings].
  #[default]
  Global,
  /// Limits of its own.
  Custom(DiskLimits),
  /// No disk alerts.
  Off,
}

/// The limits a server with this rule follows. `None`: no alerts.
pub fn disk_limits(
  rule: &DiskAlertRule,
  global: &DiskLimits,
) -> Option<DiskLimits> {
  match rule {
    DiskAlertRule::Global => Some(*global),
    DiskAlertRule::Custom(limits) => Some(*limits),
    DiskAlertRule::Off => None,
  }
}

/// An alert which is only on or off, for all servers.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum AlertSwitch {
  /// [MonitorSettings::alert_server_offline]
  ServerOffline,
  /// [MonitorSettings::alert_job_failed]
  JobFailed,
}

/// When a fixed job runs.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct JobSettings {
  /// Whether the job runs.
  pub enabled: bool,
  /// The time of day it runs at, as `HH:MM` (24 h), in the time zone
  /// of Komodo Core.
  pub time: String,
}

/// The fixed daily jobs.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum JobKind {
  RotateServerKeys,
  BackupDatabase,
}

/// A job, with how it went and when it runs next.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct JobListItem {
  pub job: JobKind,
  pub enabled: bool,
  /// The time of day it runs at, as `HH:MM`.
  pub time: String,
  /// The latest finished run, started by the schedule or by hand.
  pub last_run: Option<JobRun>,
  /// When the schedule runs it next. `None` while it is off.
  pub next_run: Option<I64>,
}

/// A finished run of a job.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct JobRun {
  /// The Update with the logs of the run.
  pub update_id: String,
  /// When it started.
  pub ts: I64,
  pub success: bool,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn disk_limits_follow_the_rule() {
    let global = DiskLimits {
      warning: 70.0,
      critical: 90.0,
    };
    let own = DiskLimits {
      warning: 90.0,
      critical: 97.0,
    };
    assert_eq!(
      disk_limits(&DiskAlertRule::Global, &global),
      Some(global)
    );
    assert_eq!(
      disk_limits(&DiskAlertRule::Custom(own), &global),
      Some(own)
    );
    assert_eq!(disk_limits(&DiskAlertRule::Off, &global), None);
  }

  #[test]
  fn limits_are_validated() {
    let validate =
      |warning, critical| DiskLimits { warning, critical }.validate();
    for (warning, critical) in
      [(75.0, 95.0), (0.5, 1.0), (99.0, 100.0)]
    {
      assert_eq!(validate(warning, critical), Ok(()));
    }
    for (warning, critical) in [
      (95.0, 75.0),
      (80.0, 80.0),
      (0.0, 95.0),
      (-5.0, 95.0),
      (75.0, 101.0),
      (f64::NAN, 95.0),
      (75.0, f64::NAN),
      (75.0, f64::INFINITY),
    ] {
      assert!(
        validate(warning, critical).is_err(),
        "{warning} / {critical}"
      );
    }
  }

  /// A stored document with only one part keeps the defaults of the
  /// others.
  #[test]
  fn missing_settings_are_the_defaults() {
    let read =
      |json| serde_json::from_value::<MonitorSettings>(json).unwrap();
    let defaults = MonitorSettings::default();
    assert_eq!(read(serde_json::json!({})), defaults);
    assert_eq!(
      (defaults.disk.warning, defaults.disk.critical),
      (75.0, 95.0)
    );
    assert_eq!(defaults.rotate_server_keys.time, "06:00");
    assert_eq!(defaults.backup_database.time, "01:00");
    assert!(defaults.alert_server_offline);
    assert!(defaults.alert_job_failed);
    assert!(defaults.rotate_server_keys.enabled);
    assert!(defaults.backup_database.enabled);
    let settings = read(serde_json::json!({
      "_id": "settings",
      "disk": { "warning": 80, "critical": 90 },
    }));
    assert_eq!(settings.disk.warning, 80.0);
    assert_eq!(settings.backup_database, defaults.backup_database);
  }
}
