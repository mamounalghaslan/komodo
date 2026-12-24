use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{
  api::write::KomodoWriteRequest,
  entities::monitor_settings::{
    AlertSwitch, JobKind, MonitorSettings,
  },
};

//

/// Set the disk limits of every server without a rule
/// of its own. They apply from the next poll of the servers, also to
/// the open alerts.
/// Response: [MonitorSettings]
#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[empty_traits(KomodoWriteRequest)]
#[response(MonitorSettings)]
#[error(mogh_error::Error)]
pub struct UpdateDiskLimits {
  /// Usage percentage which opens a WARNING alert: above 0, and below
  /// `critical`.
  pub warning: f64,
  /// Usage percentage which makes it CRITICAL: at most 100.
  pub critical: f64,
}

//

/// Turn an alert on or off. Off, its open alerts are
/// closed without a message.
/// Response: [MonitorSettings]
#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[empty_traits(KomodoWriteRequest)]
#[response(MonitorSettings)]
#[error(mogh_error::Error)]
pub struct UpdateAlertSwitch {
  pub alert: AlertSwitch,
  pub enabled: bool,
}

//

/// Turn a daily job on or off, and set its time of
/// day. No restart is needed, and a run in progress is not stopped.
/// Response: [MonitorSettings]
#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[empty_traits(KomodoWriteRequest)]
#[response(MonitorSettings)]
#[error(mogh_error::Error)]
pub struct UpdateJob {
  pub job: JobKind,
  pub enabled: bool,
  /// `HH:MM` (24 h), in the time zone of Komodo Core.
  pub time: String,
}
