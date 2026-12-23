use derive_builder::Builder;
use partial_derive2::Partial;
use serde::{Deserialize, Serialize};
use strum::Display;
use typeshare::typeshare;

use crate::{
  deserializers::{
    option_string_list_deserializer, string_list_deserializer,
  },
  entities::{
    _Serror, MaintenanceWindow, Timelength, stats::MinimalSystemStats,
  },
};

use super::{
  monitor_settings::DiskAlertRule,
  resource::{AddFilters, Resource, ResourceListItem, ResourceQuery},
};

#[cfg(feature = "utoipa")]
super::resource::alias_schema!(
  ServerSchema, "Server", Server,
  deps: [ServerConfig, ServerInfo]
);

#[typeshare]
pub type Server = Resource<ServerConfig, ServerInfo>;

#[typeshare]
pub type ServerListItem = ResourceListItem<ServerListItemInfo>;

#[cfg(feature = "utoipa")]
super::resource::alias_schema!(
  ServerListItemSchema, "ServerListItem", ServerListItem,
  deps: [ServerListItemInfo]
);

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ServerListItemInfo {
  /// The server's state.
  pub state: ServerState,
  /// The error reaching the server (its state is then `NotOk`), or
  /// the error of its Docker failing to list the containers: the
  /// server is then still `Ok` (its stats and the rest still work),
  /// while its Stacks / Deployments are `Unknown`.
  pub err: Option<_Serror>,
  /// System stats, if available
  pub stats: Option<MinimalSystemStats>,
  /// The disk limits the server follows.
  pub disk_alerts: DiskAlertRule,
  /// The server's number of physical cores.
  pub core_count: Option<u32>,
  /// The server's number of logical cores.
  pub logical_core_count: Option<u32>,
  /// Region of the server.
  pub region: String,
  /// Address of the server, or null if empty.
  pub address: Option<String>,
  /// External address of the server (reachable by users).
  /// Used with links.
  pub external_address: Option<String>,
  /// Host public ip, if it could be resolved.
  pub public_ip: Option<String>,
  /// The Komodo Periphery version.
  pub version: Option<String>,
  /// The Periphery public key the Server's connection logged in
  /// with (the key Periphery proved it holds), else the one pinned on
  /// the Server. Never the key Periphery reports of itself.
  ///
  /// Followed by a `.` and the fingerprint of Periphery's
  /// post-quantum (ML-DSA-65) key when it proved one (Periphery from
  /// v2.4 on), or one is pinned: `<public key>.<fingerprint>`.
  pub public_key: Option<String>,
  /// If a Periphery fails to authenticate to Core with invalid Periphery public key,
  /// it will be stored here to accept the connection later on. In
  /// the form of `public_key`: what the Periphery proved to hold.
  pub attempted_public_key: Option<String>,
  /// Whether terminals are disabled for this Server.
  pub terminals_disabled: bool,
  /// Whether container terminals are disabled for this Server.
  pub container_terminals_disabled: bool,
}

#[typeshare]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ServerInfo {
  /// If a Periphery fails to authenticate to Core
  /// for a disconnected server with invalid Periphery public key,
  /// it will be stored here to accept the connection later on:
  /// the key it proved to hold, followed by a `.` and the
  /// fingerprint of its post-quantum key when it proved one.
  #[serde(default)]
  pub attempted_public_key: String,
  /// The expected public key associated with
  /// private key of the periphery agent. When empty, the key of the
  /// Server's first login is pinned here (outbound: the Periphery
  /// answering at its address; inbound: a key of the Core config's
  /// `periphery_public_keys`), unless another Server has that key: a
  /// Periphery is the identity of one Server.
  #[serde(default)]
  pub public_key: String,
  /// The fingerprint of the post-quantum (ML-DSA-65) key pinned
  /// with `public_key`: Periphery has to prove both to log in, so
  /// its X25519 private key alone (computed from the public key by
  /// a quantum computer some day) logs nobody in. Pinned the first
  /// time the Periphery proves one (v2.4 or newer), or set with the
  /// key (`<public key>.<fingerprint>`). Empty while none is pinned:
  /// the X25519 key alone is accepted.
  #[serde(default)]
  pub public_key_post_quantum: String,
  /// The next public key of a Periphery key rotation in progress
  /// (RotateServerKeys, RotateAllServerKeys), accepted as well as
  /// `public_key`: Periphery switches to it after Core stored it, so
  /// a step of the rotation failing midway leaves the Server
  /// reachable. It becomes the `public_key` when the rotation
  /// completes, or Periphery logs in with it. Empty without a
  /// rotation in progress.
  #[serde(default)]
  pub pending_public_key: String,
  /// The fingerprint of the post-quantum key pinned with
  /// `pending_public_key` (see `public_key_post_quantum`), as
  /// Periphery named it when it began the rotation.
  #[serde(default)]
  pub pending_public_key_post_quantum: String,
}

#[typeshare(serialized_as = "Partial<ServerConfig>")]
pub type _PartialServerConfig = PartialServerConfig;

/// Server configuration.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Builder, Partial)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[partial_derive(Serialize, Deserialize, Debug, Clone, Default)]
#[cfg_attr(
  feature = "schemars",
  partial_derive(schemars::JsonSchema)
)]
#[diff_derive(Serialize, Deserialize, Debug, Clone, Default)]
#[partial(skip_serializing_none, from, diff)]
pub struct ServerConfig {
  /// The ws/s address of the periphery client.
  /// If unset, Server expects Periphery -> Core connection.
  #[serde(default)]
  #[builder(default)]
  pub address: String,

  /// Only relevant for Core -> Periphery connections.
  /// Whether to skip Periphery tls certificate validation.
  /// This defaults to true because Periphery generates self-signed certificates by default,
  /// but if you use valid certs you can switch this to false.
  #[serde(default = "default_insecure_tls")]
  #[builder(default = "default_insecure_tls()")]
  #[partial_default(default_insecure_tls())]
  pub insecure_tls: bool,

  /// The address to use with links for containers on the server.
  /// If empty, will use the 'address' for links.
  #[serde(default)]
  #[builder(default)]
  pub external_address: String,

  /// An optional region label
  #[serde(default)]
  #[builder(default)]
  pub region: String,

  /// Whether a server is enabled.
  /// If a server is disabled,
  /// you won't be able to perform any actions on it or see deployment's status.
  /// Default: false
  #[serde(default = "default_enabled")]
  #[builder(default = "default_enabled()")]
  #[partial_default(default_enabled())]
  pub enabled: bool,

  /// Whether to automatically rotate Server keys when
  /// RotateAllServerKeys is called.
  /// Default: true
  #[serde(default = "default_auto_rotate_keys")]
  #[builder(default = "default_auto_rotate_keys()")]
  #[partial_default(default_auto_rotate_keys())]
  pub auto_rotate_keys: bool,

  /// Sometimes the system stats reports a mount path that is not desired.
  /// Use this field to filter it out from the report.
  #[serde(default, deserialize_with = "string_list_deserializer")]
  #[partial_attr(serde(
    default,
    deserialize_with = "option_string_list_deserializer"
  ))]
  #[builder(default)]
  pub ignore_mounts: Vec<String>,

  /// Not used: nothing is deleted without a request.
  /// default: true
  #[serde(default = "default_auto_prune")]
  #[builder(default = "default_auto_prune()")]
  #[partial_default(default_auto_prune())]
  pub auto_prune: bool,

  /// Configure quick links that are displayed in the resource header
  #[serde(default, deserialize_with = "string_list_deserializer")]
  #[partial_attr(serde(
    default,
    deserialize_with = "option_string_list_deserializer"
  ))]
  #[builder(default)]
  pub links: Vec<String>,

  /// Whether to monitor any server stats beyond passing health check.
  /// default: true
  #[serde(default = "default_stats_monitoring")]
  #[builder(default = "default_stats_monitoring()")]
  #[partial_default(default_stats_monitoring())]
  pub stats_monitoring: bool,

  /// The disk usage which opens an alert: the limits every server
  /// follows (`Global`), limits of its own (`Custom`), or none (`Off`).
  #[serde(default)]
  #[builder(default)]
  pub disk_alerts: DiskAlertRule,

  /// Scheduled maintenance windows during which alerts will be suppressed.
  #[serde(default)]
  #[builder(default)]
  pub maintenance_windows: Vec<MaintenanceWindow>,
}

impl ServerConfig {
  pub fn builder() -> ServerConfigBuilder {
    ServerConfigBuilder::default()
  }
}

fn default_insecure_tls() -> bool {
  // Peripheries use self signed certs by default
  true
}

fn default_enabled() -> bool {
  false
}

fn default_auto_rotate_keys() -> bool {
  true
}

fn default_stats_monitoring() -> bool {
  true
}

fn default_auto_prune() -> bool {
  true
}

impl Default for ServerConfig {
  fn default() -> Self {
    Self {
      address: Default::default(),
      insecure_tls: default_insecure_tls(),
      external_address: Default::default(),
      enabled: default_enabled(),
      auto_rotate_keys: default_auto_rotate_keys(),
      ignore_mounts: Default::default(),
      stats_monitoring: default_stats_monitoring(),
      auto_prune: default_auto_prune(),
      links: Default::default(),
      region: Default::default(),
      disk_alerts: Default::default(),
      maintenance_windows: Default::default(),
    }
  }
}

#[cfg(feature = "utoipa")]
impl utoipa::PartialSchema for PartialServerConfig {
  fn schema()
  -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
    utoipa::schema!(#[inline] std::collections::HashMap<String, serde_json::Value>).into()
  }
}

#[cfg(feature = "utoipa")]
impl utoipa::ToSchema for PartialServerConfig {}

/// Info about Periphery configuration
#[typeshare]
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct PeripheryInformation {
  /// The Periphery version.
  pub version: String,
  /// The public key of Periphery, as it reports it (its claim): the
  /// X25519 key alone. The key it logged in with is the Server list
  /// item's `public_key`.
  pub public_key: String,
  /// Whether terminals are disabled on this Periphery server
  pub terminals_disabled: bool,
  /// Whether container exec is disabled on this Periphery server
  pub container_terminals_disabled: bool,
  /// The rate the system stats are being polled from the system
  pub stats_polling_rate: Timelength,
  /// Whether Periphery is successfully connected to docker daemon.
  pub docker_connected: bool,
  /// The host public ip, if it can be resolved.
  pub public_ip: Option<String>,
}

/// Current pending actions on the server.
#[typeshare]
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ServerActionState {
  /// Server currently pruning networks
  pub pruning_networks: bool,
  /// Server currently pruning containers
  pub pruning_containers: bool,
  /// Server currently pruning images
  pub pruning_images: bool,
  /// Server currently pruning volumes
  pub pruning_volumes: bool,
  /// Server currently pruning docker builders
  pub pruning_builders: bool,
  /// Server currently pruning builx cache
  pub pruning_buildx: bool,
  /// Server currently pruning system
  pub pruning_system: bool,
  /// Server currently starting containers.
  pub starting_containers: u32,
  /// Server currently restarting containers.
  pub restarting_containers: u32,
  /// Server currently pausing containers.
  pub pausing_containers: u32,
  /// Server currently unpausing containers.
  pub unpausing_containers: u32,
  /// Server currently stopping containers.
  pub stopping_containers: u32,
  /// Server currently destroying containers.
  pub destroying_containers: u32,
  /// Server currently scanning its disk.
  pub scanning_disk: bool,
  /// Server currently deleting what a disk scan found.
  pub cleaning_disk: bool,
}

#[typeshare]
#[derive(
  Debug,
  Clone,
  Copy,
  PartialEq,
  Eq,
  Hash,
  PartialOrd,
  Ord,
  Default,
  Display,
  Serialize,
  Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[strum(serialize_all = "kebab-case")]
pub enum ServerState {
  /// Server health check passing.
  Ok,
  /// Server is unreachable.
  #[default]
  NotOk,
  /// Server is disabled.
  Disabled,
}

/// Server-specific query
#[typeshare]
pub type ServerQuery = ResourceQuery<ServerQuerySpecifics>;

#[cfg(feature = "utoipa")]
super::resource::alias_schema!(
  ServerQuerySchema, "ServerQuery", ServerQuery,
  deps: [ServerQuerySpecifics]
);

#[typeshare]
#[derive(
  Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum ServerSortBy {
  /// Sort by name. Default.
  #[default]
  Name,
  /// Sort by region.
  Region,
  /// Sort by periphery version.
  Version,
  /// Sort by state.
  State,
  /// Sort by current cpu usage percentage.
  Cpu,
  /// Sort by current memory usage percentage.
  Memory,
  /// Sort by current disk usage percentage, of the
  /// Server's fullest disk.
  Disk,
  /// Sort by current 1m load average.
  LoadAverage,
  /// Sort by current network usage (ingress + egress).
  Network,
  /// Sort by current GPU usage percentage, averaged over the
  /// Server's GPUs. Servers without a GPU order as 0.
  Gpu,
}

#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ServerQuerySpecifics {
  /// Query only for Servers matching these states.
  /// If empty, does not filter by state.
  #[serde(default)]
  pub states: Vec<ServerState>,
}

impl AddFilters for ServerQuerySpecifics {}
