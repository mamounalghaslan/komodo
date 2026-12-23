use std::str::FromStr;

use anyhow::Context;
use async_timing_util::unix_timestamp_ms;
use indexmap::IndexMap;
use mogh_error::Serror;
use rand::RngExt as _;
use serde::{
  Deserialize, Serialize,
  de::{Visitor, value::MapAccessDeserializer},
};
use strum::{AsRefStr, Display, EnumDiscriminants, EnumString};
use typeshare::typeshare;

/// Subtypes of [Alert][alert::Alert].
pub mod alert;
/// Subtypes of [Alerter][alerter::Alerter].
pub mod alerter;
/// Subtypes of [ApiKey][api_key::ApiKey].
pub mod api_key;
/// [core config][config::core] and [periphery config][config::periphery]
pub mod config;
/// What Docker keeps on a server's disk without using it.
pub mod disk_scan;
/// Networks, Images, Containers.
pub mod docker;
/// The logging config ([LogConfig][logger::LogConfig], mogh_logger's)
/// and what Komodo logs ([LOG_APP][logger::LOG_APP]).
pub mod logger;
/// Subtypes of [LoginProvider][login_provider::LoginProvider].
pub mod login_provider;
/// Subtypes of [LoginRecord][login_record::LoginRecord].
pub mod login_record;
/// Subtypes of [MonitorSettings][monitor_settings::MonitorSettings].
pub mod monitor_settings;
/// Subtypes of [CreationKey][creation_key::CreationKey]
pub mod onboarding_key;
/// Subtypes of [Permission][permission::Permission].
pub mod permission;
/// Subtypes of [Resource][resource::Resource].
pub mod resource;
/// Subtypes of [Server][server::Server].
pub mod server;
/// Subtypes of [SigningKey][signing_key::SigningKey].
pub mod signing_key;
/// Subtypes for server stats reporting.
pub mod stats;
/// Subtypes of [Tag][tag::Tag].
pub mod tag;
/// Subtypes of [Terminal][terminal::Terminal].
pub mod terminal;
/// Subtypes of [TrustedIssuerRecord][trusted_issuer::TrustedIssuerRecord].
pub mod trusted_issuer;
/// Subtypes of [Update][update::Update].
pub mod update;
/// Subtypes of [User][user::User].
pub mod user;
/// Subtypes of [UserGroup][user_group::UserGroup].
pub mod user_group;
/// Subtypes of [Variable][variable::Variable]
pub mod variable;

#[typeshare(serialized_as = "number")]
pub type I64 = i64;
#[typeshare(serialized_as = "number")]
pub type U64 = u64;
#[typeshare(serialized_as = "number")]
pub type Usize = usize;
#[typeshare(serialized_as = "any")]
pub type MongoDocument = bson::Document;
#[typeshare(serialized_as = "any")]
pub type JsonValue = serde_json::Value;
#[typeshare(serialized_as = "MongoIdObj")]
pub type MongoId = String;
#[typeshare(serialized_as = "__Serror")]
pub type _Serror = Serror;

/// Represents an empty json object: `{}`
#[typeshare]
#[derive(
  Debug, Clone, Default, PartialEq, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct NoData {}

pub trait MergePartial: Sized {
  type Partial;
  fn merge_partial(self, partial: Self::Partial) -> Self;
}

pub fn random_string(length: usize) -> String {
  rand::rng()
    .sample_iter(&rand::distr::Alphanumeric)
    .take(length)
    .map(char::from)
    .collect()
}

pub fn all_logs_success(logs: &[update::Log]) -> bool {
  for log in logs {
    if !log.success {
      return false;
    }
  }
  true
}

/// The default of a flag a record from before the field existed is
/// read with (eg. an api key's `enabled`).
pub(crate) fn default_true() -> bool {
  true
}

pub fn optional_string(string: impl Into<String>) -> Option<String> {
  let string = string.into();
  if string.is_empty() {
    None
  } else {
    Some(string)
  }
}

pub fn optional_str(str: &str) -> Option<&str> {
  if str.is_empty() { None } else { Some(str) }
}

pub fn to_general_name(name: &str) -> String {
  name.trim().replace('\n', "_").to_string()
}

/// Enforce common docker naming rules, such as only lowercase, and no '.':
/// [a-z0-9][a-z0-9_-]*
/// Any other characters are replaced with '_',
/// and leading non-alphanumeric characters are stripped.
/// This also guards against shell injection through the name of a
/// network, as it is passed to shell commands.
pub fn to_docker_compatible_name(name: &str) -> String {
  name
    .trim()
    .to_lowercase()
    .chars()
    .map(|c| {
      if c.is_ascii_lowercase()
        || c.is_ascii_digit()
        || matches!(c, '_' | '-')
      {
        c
      } else {
        '_'
      }
    })
    .collect::<String>()
    .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
    .to_string()
}

/// Unix timestamp in milliseconds as i64
pub fn komodo_timestamp() -> i64 {
  unix_timestamp_ms() as i64
}

/// ⚠️ DO NOT USE DIRECTLY
/// This is a copy of [mogh_auth_client::api::manage::CreateApiKeyResponse] for local typeshare.
/// Use the one from mogh auth instead.
#[typeshare]
pub struct CreateApiKeyResponse {
  pub key: String,
  pub secret: String,
}

/// ⚠️ DO NOT USE DIRECTLY
/// This is a copy of [mogh_auth_client::api::manage::CreateSigningKeyResponse] for local typeshare.
/// Use the one from mogh auth instead.
#[typeshare]
pub struct CreateSigningKeyResponse {
  pub private_key: Option<String>,
}

#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct MongoIdObj {
  #[serde(rename = "$oid")]
  pub oid: String,
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct __Serror {
  pub error: String,
  pub trace: Vec<String>,
}

#[typeshare]
#[derive(Serialize, Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Version {
  pub major: i32,
  pub minor: i32,
  pub patch: i32,
}

impl<'de> Deserialize<'de> for Version {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: serde::Deserializer<'de>,
  {
    #[derive(Deserialize)]
    struct VersionInner {
      major: i32,
      minor: i32,
      patch: i32,
    }

    impl From<VersionInner> for Version {
      fn from(
        VersionInner {
          major,
          minor,
          patch,
        }: VersionInner,
      ) -> Self {
        Version {
          major,
          minor,
          patch,
        }
      }
    }

    struct VersionVisitor;

    impl<'de> Visitor<'de> for VersionVisitor {
      type Value = Version;
      fn expecting(
        &self,
        formatter: &mut std::fmt::Formatter,
      ) -> std::fmt::Result {
        write!(
          formatter,
          "version string or object | example: '0.2.4' or {{ \"major\": 0, \"minor\": 2, \"patch\": 4, }}"
        )
      }

      fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
      where
        E: serde::de::Error,
      {
        v.try_into()
          .map_err(|e| serde::de::Error::custom(format!("{e:#}")))
      }

      fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
      where
        A: serde::de::MapAccess<'de>,
      {
        Ok(
          VersionInner::deserialize(MapAccessDeserializer::new(map))?
            .into(),
        )
      }
    }

    deserializer.deserialize_any(VersionVisitor)
  }
}

impl std::fmt::Display for Version {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_fmt(format_args!(
      "{}.{}.{}",
      self.major, self.minor, self.patch
    ))
  }
}

impl TryFrom<&str> for Version {
  type Error = anyhow::Error;

  fn try_from(value: &str) -> Result<Self, Self::Error> {
    let mut split = value.split('.');
    let major = split
      .next()
      .context("must provide at least major version")?
      .parse::<i32>()
      .context("major version must be integer")?;
    let minor = split
      .next()
      .map(|minor| minor.parse::<i32>())
      .transpose()
      .context("minor version must be integer")?
      .unwrap_or_default();
    let patch = split
      .next()
      .map(|patch| patch.parse::<i32>())
      .transpose()
      .context("patch version must be integer")?
      .unwrap_or_default();
    Ok(Version {
      major,
      minor,
      patch,
    })
  }
}

impl Version {
  pub fn is_none(&self) -> bool {
    self.major == 0 && self.minor == 0 && self.patch == 0
  }
}

/// Represents a scheduled maintenance window
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct MaintenanceWindow {
  /// Name for the maintenance window (required)
  pub name: String,
  /// Description of what maintenance is performed (optional)
  #[serde(default)]
  pub description: String,
  /// The type of maintenance schedule:
  ///   - Daily (default)
  ///   - Weekly
  ///   - OneTime
  #[serde(default)]
  pub schedule_type: MaintenanceScheduleType,
  /// For Weekly schedules: Specify the day of the week (Monday, Tuesday, etc.)
  #[serde(default)]
  pub day_of_week: String,
  /// For OneTime window: ISO 8601 date format (YYYY-MM-DD)
  #[serde(default)]
  pub date: String,
  /// Start hour in 24-hour format (0-23) (optional, defaults to 0)
  #[serde(default)]
  pub hour: u8,
  /// Start minute (0-59) (optional, defaults to 0)
  #[serde(default)]
  pub minute: u8,
  /// Duration of the maintenance window in minutes (required)
  pub duration_minutes: u32,
  /// Timezone for maintenance window specificiation.
  /// If empty, will use Core timezone.
  #[serde(default)]
  pub timezone: String,
  /// Whether this maintenance window is currently enabled
  #[serde(default = "default_enabled")]
  pub enabled: bool,
}

fn default_enabled() -> bool {
  true
}

#[typeshare]
#[derive(
  Debug,
  Clone,
  Copy,
  PartialEq,
  Eq,
  Hash,
  Default,
  Serialize,
  Deserialize,
  Display,
  EnumString,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Timelength {
  /// `1-sec`
  #[serde(rename = "1-sec")]
  #[strum(serialize = "1-sec")]
  OneSecond,
  /// `2-sec`
  #[serde(rename = "2-sec")]
  #[strum(serialize = "2-sec")]
  TwoSeconds,
  /// `3-sec`
  #[serde(rename = "3-sec")]
  #[strum(serialize = "3-sec")]
  ThreeSeconds,
  /// `5-sec`
  #[serde(rename = "5-sec")]
  #[strum(serialize = "5-sec")]
  FiveSeconds,
  /// `10-sec`
  #[serde(rename = "10-sec")]
  #[strum(serialize = "10-sec")]
  TenSeconds,
  /// `15-sec`
  #[serde(rename = "15-sec")]
  #[strum(serialize = "15-sec")]
  FifteenSeconds,
  /// `30-sec`
  #[serde(rename = "30-sec")]
  #[strum(serialize = "30-sec")]
  ThirtySeconds,
  #[default]
  /// `1-min`
  #[serde(rename = "1-min")]
  #[strum(serialize = "1-min")]
  OneMinute,
  /// `2-min`
  #[serde(rename = "2-min")]
  #[strum(serialize = "2-min")]
  TwoMinutes,
  /// `3-min`
  #[serde(rename = "3-min")]
  #[strum(serialize = "3-min")]
  ThreeMinutes,
  /// `5-min`
  #[serde(rename = "5-min")]
  #[strum(serialize = "5-min")]
  FiveMinutes,
  /// `10-min`
  #[serde(rename = "10-min")]
  #[strum(serialize = "10-min")]
  TenMinutes,
  /// `15-min`
  #[serde(rename = "15-min")]
  #[strum(serialize = "15-min")]
  FifteenMinutes,
  /// `30-min`
  #[serde(rename = "30-min")]
  #[strum(serialize = "30-min")]
  ThirtyMinutes,
  /// `1-hr`
  #[serde(rename = "1-hr")]
  #[strum(serialize = "1-hr")]
  OneHour,
  /// `2-hr`
  #[serde(rename = "2-hr")]
  #[strum(serialize = "2-hr")]
  TwoHours,
  /// `3-hr`
  #[serde(rename = "3-hr")]
  #[strum(serialize = "3-hr")]
  ThreeHours,
  /// `6-hr`
  #[serde(rename = "6-hr")]
  #[strum(serialize = "6-hr")]
  SixHours,
  /// `8-hr`
  #[serde(rename = "8-hr")]
  #[strum(serialize = "8-hr")]
  EightHours,
  /// `12-hr`
  #[serde(rename = "12-hr")]
  #[strum(serialize = "12-hr")]
  TwelveHours,
  /// `1-day`
  #[serde(rename = "1-day")]
  #[strum(serialize = "1-day")]
  OneDay,
  /// `2-day`
  #[serde(rename = "2-day")]
  #[strum(serialize = "2-day")]
  TwoDays,
  /// `3-day`
  #[serde(rename = "3-day")]
  #[strum(serialize = "3-day")]
  ThreeDays,
  /// `1-wk`
  #[serde(rename = "1-wk")]
  #[strum(serialize = "1-wk")]
  OneWeek,
  /// `2-wk`
  #[serde(rename = "2-wk")]
  #[strum(serialize = "2-wk")]
  TwoWeeks,
  /// `30-day`
  #[serde(rename = "30-day")]
  #[strum(serialize = "30-day")]
  ThirtyDays,
}

impl TryInto<async_timing_util::Timelength> for Timelength {
  type Error = anyhow::Error;
  fn try_into(
    self,
  ) -> Result<async_timing_util::Timelength, Self::Error> {
    async_timing_util::Timelength::from_str(&self.to_string())
      .context("failed to parse timelength?")
  }
}

/// Days of the week. Parses the full names (as the UI and the
/// serialized form write them), lowercase names and abbreviations.
#[typeshare]
#[derive(
  Debug,
  Clone,
  Copy,
  PartialEq,
  Eq,
  Default,
  EnumString,
  Serialize,
  Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum DayOfWeek {
  #[default]
  #[serde(alias = "monday", alias = "Mon", alias = "mon")]
  #[strum(
    serialize = "Monday",
    serialize = "monday",
    serialize = "Mon",
    serialize = "mon"
  )]
  Monday,
  #[serde(alias = "tuesday", alias = "Tue", alias = "tue")]
  #[strum(
    serialize = "Tuesday",
    serialize = "tuesday",
    serialize = "Tue",
    serialize = "tue"
  )]
  Tuesday,
  #[serde(alias = "wednesday", alias = "Wed", alias = "wed")]
  #[strum(
    serialize = "Wednesday",
    serialize = "wednesday",
    serialize = "Wed",
    serialize = "wed"
  )]
  Wednesday,
  #[serde(
    alias = "thursday",
    alias = "Thurs",
    alias = "thurs",
    alias = "Thu",
    alias = "thu"
  )]
  #[strum(
    serialize = "Thursday",
    serialize = "thursday",
    serialize = "Thurs",
    serialize = "thurs",
    serialize = "Thu",
    serialize = "thu"
  )]
  Thursday,
  #[serde(alias = "friday", alias = "Fri", alias = "fri")]
  #[strum(
    serialize = "Friday",
    serialize = "friday",
    serialize = "Fri",
    serialize = "fri"
  )]
  Friday,
  #[serde(alias = "saturday", alias = "Sat", alias = "sat")]
  #[strum(
    serialize = "Saturday",
    serialize = "saturday",
    serialize = "Sat",
    serialize = "sat"
  )]
  Saturday,
  #[serde(alias = "sunday", alias = "Sun", alias = "sun")]
  #[strum(
    serialize = "Sunday",
    serialize = "sunday",
    serialize = "Sun",
    serialize = "sun"
  )]
  Sunday,
}

/// Types of maintenance schedules
#[typeshare]
#[derive(
  Debug,
  Clone,
  Copy,
  PartialEq,
  Default,
  EnumString,
  Serialize,
  Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum MaintenanceScheduleType {
  /// Daily at the specified time
  #[default]
  Daily,
  /// Weekly on the specified day and time
  Weekly,
  /// One-time maintenance on a specific date and time
  OneTime, // ISO 8601 date format (YYYY-MM-DD)
}

/// One representative IANA zone for each distinct base UTC offset in the tz database.
/// https://en.wikipedia.org/wiki/List_of_tz_database_time_zones.
///
/// And `America/Vancouver`: British Columbia has had no daylight saving
/// time since November 2026, so no other zone listed here follows it.
///
/// The `serde`/`strum` renames ensure the canonical identifier is used
/// when serializing or parsing from a string such as `"Etc/UTC"`.
#[typeshare]
#[derive(
  Debug,
  Clone,
  Copy,
  PartialEq,
  Default,
  EnumString,
  Serialize,
  Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum IanaTimezone {
  /// UTC−12:00
  #[serde(rename = "Etc/GMT+12")]
  #[strum(serialize = "Etc/GMT+12")]
  EtcGmtMinus12,

  /// UTC−11:00
  #[serde(rename = "Pacific/Pago_Pago")]
  #[strum(serialize = "Pacific/Pago_Pago")]
  PacificPagoPago,

  /// UTC−10:00
  #[serde(rename = "Pacific/Honolulu")]
  #[strum(serialize = "Pacific/Honolulu")]
  PacificHonolulu,

  /// UTC−09:30
  #[serde(rename = "Pacific/Marquesas")]
  #[strum(serialize = "Pacific/Marquesas")]
  PacificMarquesas,

  /// UTC−09:00
  #[serde(rename = "America/Anchorage")]
  #[strum(serialize = "America/Anchorage")]
  AmericaAnchorage,

  /// UTC−08:00
  #[serde(rename = "America/Los_Angeles")]
  #[strum(serialize = "America/Los_Angeles")]
  AmericaLosAngeles,

  /// UTC−07:00, without daylight saving time (British Columbia)
  #[serde(rename = "America/Vancouver")]
  #[strum(serialize = "America/Vancouver")]
  AmericaVancouver,

  /// UTC−07:00
  #[serde(rename = "America/Denver")]
  #[strum(serialize = "America/Denver")]
  AmericaDenver,

  /// UTC−06:00
  #[serde(rename = "America/Chicago")]
  #[strum(serialize = "America/Chicago")]
  AmericaChicago,

  /// UTC−05:00
  #[serde(rename = "America/New_York")]
  #[strum(serialize = "America/New_York")]
  AmericaNewYork,

  /// UTC−04:00
  #[serde(rename = "America/Halifax")]
  #[strum(serialize = "America/Halifax")]
  AmericaHalifax,

  /// UTC−03:30
  #[serde(rename = "America/St_Johns")]
  #[strum(serialize = "America/St_Johns")]
  AmericaStJohns,

  /// UTC−03:00
  #[serde(rename = "America/Sao_Paulo")]
  #[strum(serialize = "America/Sao_Paulo")]
  AmericaSaoPaulo,

  /// UTC−02:00
  #[serde(rename = "America/Noronha")]
  #[strum(serialize = "America/Noronha")]
  AmericaNoronha,

  /// UTC−01:00
  #[serde(rename = "Atlantic/Azores")]
  #[strum(serialize = "Atlantic/Azores")]
  AtlanticAzores,

  /// UTC±00:00
  #[default]
  #[serde(rename = "Etc/UTC")]
  #[strum(serialize = "Etc/UTC")]
  EtcUtc,

  /// UTC+01:00
  #[serde(rename = "Europe/Berlin")]
  #[strum(serialize = "Europe/Berlin")]
  EuropeBerlin,

  /// UTC+02:00
  #[serde(rename = "Europe/Bucharest")]
  #[strum(serialize = "Europe/Bucharest")]
  EuropeBucharest,

  /// UTC+03:00
  #[serde(rename = "Europe/Moscow")]
  #[strum(serialize = "Europe/Moscow")]
  EuropeMoscow,

  /// UTC+03:30
  #[serde(rename = "Asia/Tehran")]
  #[strum(serialize = "Asia/Tehran")]
  AsiaTehran,

  /// UTC+04:00
  #[serde(rename = "Asia/Dubai")]
  #[strum(serialize = "Asia/Dubai")]
  AsiaDubai,

  /// UTC+04:30
  #[serde(rename = "Asia/Kabul")]
  #[strum(serialize = "Asia/Kabul")]
  AsiaKabul,

  /// UTC+05:00
  #[serde(rename = "Asia/Karachi")]
  #[strum(serialize = "Asia/Karachi")]
  AsiaKarachi,

  /// UTC+05:30
  #[serde(rename = "Asia/Kolkata")]
  #[strum(serialize = "Asia/Kolkata")]
  AsiaKolkata,

  /// UTC+05:45
  #[serde(rename = "Asia/Kathmandu")]
  #[strum(serialize = "Asia/Kathmandu")]
  AsiaKathmandu,

  /// UTC+06:00
  #[serde(rename = "Asia/Dhaka")]
  #[strum(serialize = "Asia/Dhaka")]
  AsiaDhaka,

  /// UTC+06:30
  #[serde(rename = "Asia/Yangon")]
  #[strum(serialize = "Asia/Yangon")]
  AsiaYangon,

  /// UTC+07:00
  #[serde(rename = "Asia/Bangkok")]
  #[strum(serialize = "Asia/Bangkok")]
  AsiaBangkok,

  /// UTC+08:00
  #[serde(rename = "Asia/Shanghai")]
  #[strum(serialize = "Asia/Shanghai")]
  AsiaShanghai,

  /// UTC+08:45
  #[serde(rename = "Australia/Eucla")]
  #[strum(serialize = "Australia/Eucla")]
  AustraliaEucla,

  /// UTC+09:00
  #[serde(rename = "Asia/Tokyo")]
  #[strum(serialize = "Asia/Tokyo")]
  AsiaTokyo,

  /// UTC+09:30
  #[serde(rename = "Australia/Adelaide")]
  #[strum(serialize = "Australia/Adelaide")]
  AustraliaAdelaide,

  /// UTC+10:00
  #[serde(rename = "Australia/Sydney")]
  #[strum(serialize = "Australia/Sydney")]
  AustraliaSydney,

  /// UTC+10:30
  #[serde(rename = "Australia/Lord_Howe")]
  #[strum(serialize = "Australia/Lord_Howe")]
  AustraliaLordHowe,

  /// UTC+11:00
  #[serde(rename = "Pacific/Port_Moresby")]
  #[strum(serialize = "Pacific/Port_Moresby")]
  PacificPortMoresby,

  /// UTC+12:00
  #[serde(rename = "Pacific/Auckland")]
  #[strum(serialize = "Pacific/Auckland")]
  PacificAuckland,

  /// UTC+12:45
  #[serde(rename = "Pacific/Chatham")]
  #[strum(serialize = "Pacific/Chatham")]
  PacificChatham,

  /// UTC+13:00
  #[serde(rename = "Pacific/Tongatapu")]
  #[strum(serialize = "Pacific/Tongatapu")]
  PacificTongatapu,

  /// UTC+14:00
  #[serde(rename = "Pacific/Kiritimati")]
  #[strum(serialize = "Pacific/Kiritimati")]
  PacificKiritimati,
}

#[typeshare]
#[derive(
  Debug,
  Clone,
  PartialEq,
  Eq,
  Hash,
  Serialize,
  Deserialize,
  Default,
  Display,
  EnumString,
  AsRefStr,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum Operation {
  // do nothing
  #[default]
  None,

  // Server
  CreateServer,
  UpdateServer,
  UpdateServerKey,
  DeleteServer,
  RenameServer,
  StartContainer,
  RestartContainer,
  PauseContainer,
  UnpauseContainer,
  StopContainer,
  DestroyContainer,
  StartAllContainers,
  RestartAllContainers,
  PauseAllContainers,
  UnpauseAllContainers,
  StopAllContainers,
  PruneContainers,
  CreateNetwork,
  DeleteNetwork,
  PruneNetworks,
  DeleteImage,
  PruneImages,
  DeleteVolume,
  PruneVolumes,
  PruneDockerBuilders,
  PruneBuildx,
  PruneSystem,
  ScanDisk,
  CleanDisk,

  // Alerter
  CreateAlerter,
  UpdateAlerter,
  RenameAlerter,
  DeleteAlerter,
  TestAlerter,
  SendAlert,

  // Maintenance
  BackupCoreDatabase,
  RotateAllServerKeys,
  RotateCoreKeys,
  /// The disk limits or a daily job changed.
  UpdateMonitorSettings,
  /// Core upgraded the database of an older version.
  UpgradeDatabase,

  // Variable
  CreateVariable,
  UpdateVariableValue,
  /// A Variable made secret, or no longer secret (which discloses
  /// its value to every user from then on).
  UpdateVariableIsSecret,
  DeleteVariable,

  // Login Provider
  CreateLoginProvider,
  UpdateLoginProvider,
  DeleteLoginProvider,

  // Trusted Issuer
  CreateTrustedIssuer,
  UpdateTrustedIssuer,
  DeleteTrustedIssuer,

  /// An operation this version doesn't have, under the name it was
  /// recorded with, so that history stays readable and is written
  /// back unchanged. Must stay the last variant.
  #[typeshare(skip)]
  #[serde(untagged)]
  #[strum(default, transparent)]
  Removed(String),
}

#[typeshare]
#[derive(
  Serialize,
  Deserialize,
  Debug,
  Default,
  Display,
  EnumString,
  PartialEq,
  Hash,
  Eq,
  Clone,
  Copy,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum SearchCombinator {
  #[default]
  Or,
  And,
}

#[typeshare]
#[derive(
  Serialize,
  Deserialize,
  Debug,
  PartialEq,
  Hash,
  Eq,
  Clone,
  Copy,
  Default,
  Display,
  EnumString,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "UPPERCASE")]
#[strum(serialize_all = "UPPERCASE")]
pub enum TerminationSignal {
  #[serde(alias = "1")]
  SigHup,
  #[serde(alias = "2")]
  SigInt,
  #[serde(alias = "3")]
  SigQuit,
  #[default]
  #[serde(alias = "15")]
  SigTerm,
}

/// Used to reference a specific resource across all resource types
#[typeshare]
#[derive(
  Debug,
  Clone,
  PartialEq,
  Eq,
  Hash,
  Serialize,
  Deserialize,
  EnumDiscriminants,
)]
#[strum_discriminants(name(ResourceTargetVariant))]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
  not(feature = "utoipa"),
  strum_discriminants(derive(
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    AsRefStr
  ))
)]
#[cfg_attr(
  feature = "utoipa",
  strum_discriminants(derive(
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    AsRefStr,
    utoipa::ToSchema
  ))
)]
#[serde(tag = "type", content = "id")]
pub enum ResourceTarget {
  System(String),
  Server(String),
  Alerter(String),
  // A target of a type this version doesn't have, kept as it was
  // recorded. Must stay the last variant. (Not a doc comment: the
  // discriminant would copy it.)
  #[typeshare(skip)]
  #[serde(untagged)]
  Removed {
    r#type: String,
    id: String,
  },
}

impl ResourceTarget {
  pub fn system() -> ResourceTarget {
    Self::System("system".to_string())
  }
}

impl Default for ResourceTarget {
  fn default() -> Self {
    ResourceTarget::system()
  }
}

impl ResourceTarget {
  pub fn is_empty(&self) -> bool {
    match self {
      ResourceTarget::System(id) => id.is_empty(),
      ResourceTarget::Server(id) => id.is_empty(),
      ResourceTarget::Alerter(id) => id.is_empty(),
      ResourceTarget::Removed { id, .. } => id.is_empty(),
    }
  }

  /// The name of the target's type as it is stored (`target.type`).
  /// Unlike the variant, it keeps the name of a removed type.
  pub fn type_name(&self) -> String {
    match self {
      ResourceTarget::Removed { r#type, .. } => r#type.clone(),
      target => target.extract_variant().to_string(),
    }
  }

  pub fn extract_variant(&self) -> ResourceTargetVariant {
    self.into()
  }

  pub fn extract_variant_id(
    &self,
  ) -> (ResourceTargetVariant, &String) {
    let id = match self {
      ResourceTarget::System(id) => id,
      ResourceTarget::Server(id) => id,
      ResourceTarget::Alerter(id) => id,
      ResourceTarget::Removed { id, .. } => id,
    };
    (self.into(), id)
  }
}

impl From<&server::Server> for ResourceTarget {
  fn from(server: &server::Server) -> Self {
    Self::Server(server.id.clone())
  }
}

impl From<&alerter::Alerter> for ResourceTarget {
  fn from(alerter: &alerter::Alerter) -> Self {
    Self::Alerter(alerter.id.clone())
  }
}

/// Reads a map keyed by resource type (User and UserGroup `all`,
/// User `recents`), leaving out the types this version doesn't have.
/// Nothing stored is lost by it: these maps are written one key at a
/// time, never as a whole.
pub(crate) fn known_resource_types<'de, D, V, M>(
  deserializer: D,
) -> Result<M, D::Error>
where
  D: serde::Deserializer<'de>,
  V: Deserialize<'de>,
  M: FromIterator<(ResourceTargetVariant, V)>,
{
  let map = IndexMap::<String, V>::deserialize(deserializer)?;
  Ok(
    map
      .into_iter()
      .filter_map(|(name, value)| Some((name.parse().ok()?, value)))
      .collect(),
  )
}

impl ResourceTargetVariant {
  /// These need to use snake case
  pub fn toml_header(&self) -> &'static str {
    match self {
      ResourceTargetVariant::System => "system",
      ResourceTargetVariant::Server => "server",
      ResourceTargetVariant::Alerter => "alerter",
      ResourceTargetVariant::Removed => "removed",
    }
  }
}

/// Used with ExecuteTerminal to capture the exit code
pub const KOMODO_EXIT_CODE: &str = "__KOMODO_EXIT_CODE:";

/// Marks a value Core stores encrypted on the database (secrets,
/// and the environments and file contents of resource configs).
/// Core decrypts them before they reach the api, so a value with
/// this prefix is only seen as stored. The deserializers which
/// normalize a field (eg. add the last line break) leave such a
/// value as it is, since it is opened after reading.
pub const ENCRYPTED_VALUE_PREFIX: &str = "enc:v1:";

/// Whether the value carries [ENCRYPTED_VALUE_PREFIX].
pub fn is_encrypted_value(value: &str) -> bool {
  value.starts_with(ENCRYPTED_VALUE_PREFIX)
}

/// The UI link to a resource on `host`.
pub fn resource_link(
  host: &str,
  resource_type: ResourceTargetVariant,
  id: &str,
) -> String {
  let path = match resource_type {
    // System has no page of its own: its Updates are listed there.
    ResourceTargetVariant::System => String::from("/updates"),
    ResourceTargetVariant::Server => {
      format!("/servers/{id}")
    }
    ResourceTargetVariant::Alerter => {
      format!("/alerters/{id}")
    }
    // Nothing to open: the history it is in is listed here.
    ResourceTargetVariant::Removed => String::from("/updates"),
  };
  format!("{host}{path}")
}

#[cfg(test)]
mod tests {
  use super::DayOfWeek;

  /// Every target has a link, System included (it panicked).
  #[test]
  fn resource_links_cover_every_target() {
    use super::{ResourceTargetVariant, resource_link};
    assert_eq!(
      resource_link(
        "https://komodo",
        ResourceTargetVariant::System,
        ""
      ),
      "https://komodo/updates"
    );
    assert_eq!(
      resource_link(
        "https://komodo",
        ResourceTargetVariant::Server,
        "id"
      ),
      "https://komodo/servers/id"
    );
  }

  /// Updates and Alerts keep the names of what 3.0 removes. Each
  /// entry of the fixture, recorded from 2.4, has to load and be
  /// written back under the same names, whichever variants are left.
  /// Reads only the fixture, so it holds as variants are deleted.
  #[test]
  fn every_2_4_name_still_loads() {
    use super::{
      alert::{Alert, AlertDataVariant},
      update::Update,
    };
    use serde::{Deserialize, Serialize, de::DeserializeOwned};
    use serde_json::Value;

    fn check<T: Serialize + DeserializeOwned>(
      entry: &Value,
      paths: &[&str],
    ) -> Result<(), String> {
      let same = |written: &Value, form: &str| {
        paths.iter().try_for_each(|path| {
          let (got, want) =
            (written.pointer(path), entry.pointer(path));
          (got == want).then_some(()).ok_or_else(|| {
            format!("{form} {path}: {got:?} instead of {want:?}")
          })
        })
      };
      let loaded = T::deserialize(entry)
        .map_err(|e| format!("JSON: {e} | {entry}"))?;
      same(&serde_json::to_value(&loaded).unwrap(), "JSON")?;
      // The bytes, as the database driver reads them.
      let stored = bson::to_vec(entry).unwrap();
      let loaded = bson::from_slice::<T>(&stored)
        .map_err(|e| format!("BSON: {e} | {entry}"))?;
      let written = bson::to_vec(&loaded).unwrap();
      same(&bson::from_slice(&written).unwrap(), "BSON")
    }

    let history: Value = serde_json::from_str(include_str!(
      "../../../../../bin/core/tests/fixtures/history-2.4.json"
    ))
    .unwrap();
    let mut failures = Vec::new();
    for update in history["updates"].as_array().unwrap() {
      failures.extend(
        check::<Update>(update, &["/operation", "/target"]).err(),
      );
    }
    for alert in history["alerts"].as_array().unwrap() {
      // A kind which is left may gain fields; one which is gone is
      // kept whole. One which is left but no longer reads its old
      // data would pass for a gone one.
      let kind = &alert["data"]["type"];
      let kept_whole = matches!(
        Alert::deserialize(alert).map(|a| a.data),
        Ok(super::alert::AlertData::Removed { .. })
      );
      if kept_whole && AlertDataVariant::deserialize(kind).is_ok() {
        failures.push(format!("{kind} no longer reads its old data"));
      }
      let data = if kept_whole { "/data" } else { "/data/type" };
      failures
        .extend(check::<Alert>(alert, &["/target", data]).err());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
  }

  /// The stored documents 3.0 reads which name resource types or
  /// alert kinds load with names it doesn't have (`ServerTemplate`,
  /// `Widget`), and with those of 2.4 once their variants are gone.
  /// Reads only the fixture.
  #[test]
  fn documents_naming_removed_types_still_load() {
    use super::{
      ResourceTargetVariant, alerter::Alerter,
      permission::Permission, user::User, user_group::UserGroup,
    };
    use serde::{Serialize, de::DeserializeOwned};
    use serde_json::Value;

    /// As JSON and as the database's bytes, written back.
    fn written<T: Serialize + DeserializeOwned>(
      document: &Value,
    ) -> [Value; 2] {
      let from_json = T::deserialize(document).unwrap();
      let stored = bson::to_vec(document).unwrap();
      let from_bson = bson::from_slice::<T>(&stored).unwrap();
      let from_bson = bson::to_vec(&from_bson).unwrap();
      [
        serde_json::to_value(from_json).unwrap(),
        bson::from_slice(&from_bson).unwrap(),
      ]
    }

    /// The entries of the types which are left, unchanged.
    fn known(map: &Value) -> Value {
      let known = map
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, _)| {
          name.parse::<ResourceTargetVariant>().is_ok()
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect::<serde_json::Map<_, _>>();
      assert!(!known.is_empty() && !known.contains_key("Widget"));
      Value::Object(known)
    }

    let history: Value = serde_json::from_str(include_str!(
      "../../../../../bin/core/tests/fixtures/history-2.4.json"
    ))
    .unwrap();
    let each = |kind: &str| history[kind].as_array().unwrap().clone();

    for user in each("users") {
      for written in written::<User>(&user) {
        assert_eq!(written["all"], known(&user["all"]));
        assert_eq!(written["recents"], known(&user["recents"]));
      }
    }
    for group in each("user_groups") {
      for written in written::<UserGroup>(&group) {
        assert_eq!(written["all"], known(&group["all"]));
      }
    }
    // Every entry stays: a filter which lost its entries would be
    // empty, which means everything.
    for alerter in each("alerters") {
      for written in written::<Alerter>(&alerter) {
        for list in ["alert_types", "resources", "except_resources"] {
          assert_eq!(
            written["config"][list], alerter["config"][list],
            "{list}"
          );
        }
      }
    }
    for permission in each("permissions") {
      for written in written::<Permission>(&permission) {
        assert_eq!(
          written["resource_target"],
          permission["resource_target"]
        );
      }
    }
  }

  /// The UI and the serialized form use the full day names.
  #[test]
  fn day_of_week_parses_full_names() {
    use std::str::FromStr as _;
    for (input, day) in [
      ("Monday", DayOfWeek::Monday),
      ("Tuesday", DayOfWeek::Tuesday),
      ("Wednesday", DayOfWeek::Wednesday),
      ("Thursday", DayOfWeek::Thursday),
      ("Friday", DayOfWeek::Friday),
      ("Saturday", DayOfWeek::Saturday),
      ("Sunday", DayOfWeek::Sunday),
      ("tuesday", DayOfWeek::Tuesday),
      ("Tue", DayOfWeek::Tuesday),
      ("thurs", DayOfWeek::Thursday),
      // The common abbreviation.
      ("Thu", DayOfWeek::Thursday),
      ("thu", DayOfWeek::Thursday),
    ] {
      assert_eq!(DayOfWeek::from_str(input).unwrap(), day, "{input}");
      assert_eq!(
        serde_json::from_value::<DayOfWeek>(serde_json::json!(input))
          .unwrap(),
        day,
        "{input}"
      );
    }
  }
}
