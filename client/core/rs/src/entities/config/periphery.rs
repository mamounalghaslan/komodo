//! # Configuring the Tegu agent
//!
//! The agent's configuration is passed in three ways:
//! 1. Command line args ([CliArgs])
//! 2. Environment Variables: `PERIPHERY_` and the field's path in
//!    uppercase (`PERIPHERY_LOGGING_LEVEL` for `logging.level`), each
//!    also as `<NAME>_FILE` holding the value in a file. The
//!    example file (`config/periphery.config.toml`)
//!    names the variable of each field. A blank variable counts as
//!    unset.
//! 3. Configuration File ([PeripheryConfig])
//!
//! The final configuration is built by combining parameters
//! passed through the different methods. The priority of the args is
//! strictly hierarchical, meaning params passed with [CliArgs] have top priority,
//! followed by those passed in the environment, followed by those passed in
//! the configuration file.
//!

use clap::Parser;
use mogh_request_ip::cidr::{CidrSet, parse_cidr};
use serde::Deserialize;
use std::{
  path::{Path, PathBuf},
  sync::OnceLock,
};

use crate::{
  deserializers::{
    option_string_list_deserializer, string_list_deserializer,
  },
  entities::{
    Timelength,
    logger::{self, LogConfig},
  },
};

use super::empty_or_redacted;

/// # The agent's Command Line Arguments.
///
/// This structure represents the agent's command line arguments used to
/// configure the agent. A help manual for the `periphery` binary
/// can be printed using `/path/to/periphery --help`.
///
/// Example command:
/// ```sh
/// periphery \
///   --config-path /path/to/periphery.config.base.toml \
///   --config-path /other_path/to/overide-periphery-config-directory \
///   --config-keyword '*periphery*' \
///   --config-keyword '*config.*' \
///   --merge-nested-config true \
///   --extend-config-arrays false \
///   --log-level info
/// ```
#[derive(Parser)]
#[command(name = "periphery", author, about, version)]
pub struct CliArgs {
  /// Additional utilities.
  #[command(subcommand)]
  pub command: Option<Command>,

  /// Sets the path of a config file or directory to use.
  /// Can use multiple times
  #[arg(long, short = 'c')]
  pub config_path: Option<Vec<PathBuf>>,

  /// Which files of a config directory are read:
  /// wildcard patterns matching the whole file name
  /// (`*` matches any sequence, `?` one character).
  /// Can use multiple times to match multiple patterns independently.
  /// Default: `*config.*`
  #[arg(long, short = 'm')]
  pub config_keyword: Option<Vec<String>>,

  /// Merges nested configs, eg. logging.
  /// Will override the equivalent env configuration.
  /// Default: true
  #[arg(long)]
  pub merge_nested_config: Option<bool>,

  /// Extends config arrays, eg. allowed_ips, core_public_keys.
  /// Will override the equivalent env configuration.
  /// Default: true
  #[arg(long)]
  pub extend_config_arrays: Option<bool>,

  /// Configure the logging level: error, warn, info, debug, trace.
  /// Default: info
  /// If passed, will override any other log_level set.
  #[arg(long)]
  pub log_level: Option<tracing::Level>,
}

#[derive(Debug, Clone, clap::Subcommand)]
pub enum Command {
  /// Core - agent private / public key utilities. (alias: `k`)
  ///
  /// The X25519 key pairs Core and the agent authenticate their
  /// connection with (`private_key`, `core_public_keys`, a Server's
  /// public key, an onboarding key).
  #[clap(alias = "k")]
  Key {
    #[command(subcommand)]
    command: mogh_pki::cli::KeyCommand,
  },
}

/// # The agent's Configuration File
///
/// Refer to the example file (`config/periphery.config.toml`) for a full example.
#[derive(Debug, Clone, Deserialize)]
pub struct PeripheryConfig {
  /// The private key used with noise handshake.
  ///
  /// Supports openssl generated pem file, `openssl genpkey -algorithm X25519 -out private.key`.
  /// To load from file, use `private_key = "file:/path/to/private.key"`
  ///
  /// A key given inline must be PKCS#8 (pem, or base64 der as
  /// `periphery key gen` prints it) or exactly 32 raw bytes: a shorter
  /// value would make a guessable key, and stops the agent at startup.
  ///
  /// If a file is specified and does not exist, will try to generate one at the path
  /// and use it going forward.
  ///
  /// Default: ${root_directory}/keys/periphery.key
  ///
  /// The agent image sets it through the environment
  /// (`PERIPHERY_PRIVATE_KEY=file:/config/keys/periphery.key`), which
  /// overrides a config file: change it there with
  /// `PERIPHERY_PRIVATE_KEY` / `PERIPHERY_PRIVATE_KEY_FILE`.
  /// `PERIPHERY_PRIVATE_KEY_FILE=/path` names the key file (the same
  /// as `PERIPHERY_PRIVATE_KEY=file:/path`), it doesn't hold the key.
  /// A key file holds pem, base64 der, or exactly 32 raw bytes (one
  /// trailing line break allowed); one named by
  /// `PERIPHERY_PRIVATE_KEY_FILE` holding a shorter raw value (the
  /// value was trimmed and zero padded before 2.4) stops the agent at
  /// startup.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub private_key: Option<String>,

  /// Provide an onboarding key to use with the new Server
  /// creation flow.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub onboarding_key: Option<String>,

  /// The public keys Core may have. Checked on every Core connection,
  /// inbound (Core -> agent) and outbound (agent -> Core).
  ///
  /// Supports openssl generated pem file, `openssl pkey -in private.key -pubout -out public.key`.
  /// To load from file, include `file:/path/to/public.key` in the list.
  ///
  /// Default: `["file:${root_directory}/keys/core.pub"]`. Until that
  /// file exists, the first Core which connects (in either direction)
  /// is trusted, and its public key is written there (pinned). To
  /// trust another Core later, update the file and restart the agent.
  /// A Core key rotation rewrites the pin file of that Core; a pin
  /// file which is a symlink is written where it points (the link
  /// stays).
  ///
  /// Set but without a key (`""`, `[]`, an empty
  /// `PERIPHERY_CORE_PUBLIC_KEYS`) stops the agent at startup: leave it
  /// out for the default pin.
  #[serde(
    default,
    alias = "core_public_key",
    deserialize_with = "option_string_list_deserializer",
    skip_serializing_if = "Option::is_none"
  )]
  pub core_public_keys: Option<Vec<String>>,

  // =======================
  // = OUTBOUND CONNECTION =
  // =======================
  /// Address of Tegu Core when connecting outbound
  #[serde(
    default,
    alias = "core_address",
    deserialize_with = "string_list_deserializer"
  )]
  pub core_addresses: Vec<String>,

  /// Allow the agent to connect to Core
  /// without validating the Core certs
  #[serde(default)]
  pub core_tls_insecure_skip_verify: bool,

  /// Server name / id to connect as
  #[serde(default)]
  pub connect_as: String,

  // ======================
  // = INBOUND CONNECTION =
  // ======================
  /// Enable the inbound connection server.
  ///
  /// - If `core_addresses` set, defaults to `false`.
  /// - If `core_addresses` unset, defaults to `true`.
  pub server_enabled: Option<bool>,

  /// The port the agent will run on.
  /// Default: `8120`
  #[serde(default = "default_periphery_port")]
  pub port: u16,

  /// IP address the agent's server binds to.
  /// Default: [::].
  #[serde(default = "default_periphery_bind_ip")]
  pub bind_ip: String,

  /// Limits which IP addresses are allowed to call the api:
  /// ip addresses or subnets (CIDR), eg. `10.0.0.1`, `10.0.0.0/24`.
  /// An entry which is neither keeps the agent from starting, as
  /// leaving it out could leave the list empty, which allows all.
  /// IPv4 clients connecting over IPv6 (`::ffff:10.0.0.1`) match
  /// their IPv4 entries, and the other way around.
  /// Default: none
  ///
  /// Note: this should be configured to increase security.
  #[serde(default, deserialize_with = "allowed_ips")]
  pub allowed_ips: CidrSet,

  /// Whether to enable ssl.
  /// Default: true
  #[serde(default = "default_ssl_enabled")]
  pub ssl_enabled: bool,

  /// Path to the ssl key.
  /// Default: `${root_directory}/ssl/key.pem`.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub ssl_key_file: Option<String>,

  /// Path to the ssl cert.
  /// Default: `${root_directory}/ssl/cert.pem`.
  ///
  /// A renewed key / cert written to `ssl_key_file` / `ssl_cert_file`
  /// is served within a minute, without a restart.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub ssl_cert_file: Option<String>,

  /// How long a client (Core connecting to the agent) has to send
  /// the headers of a request, in seconds, counted from the
  /// connection being accepted (after the TLS handshake) or, on a
  /// kept alive HTTP/1 connection, from the previous response.
  /// Clients which don't are disconnected (slowloris). Doesn't affect
  /// established websockets. `0` waits without a limit.
  /// Default: 30
  #[serde(default = "default_http_header_read_timeout_seconds")]
  pub http_header_read_timeout_seconds: u64,

  // ==================
  // = OTHER SETTINGS =
  // ==================
  /// The directory the agent keeps its files in: its keys
  /// (`${root_directory}/keys`) and the ssl certificate
  /// (`${root_directory}/ssl`), unless their own settings say otherwise.
  ///
  /// Default: `/etc/tegu`, or `/etc/komodo` (an install which came from
  /// Komodo 2.4) where only that one exists, or only that one of the
  /// two holds the agent's own key (`keys/periphery.key`). Where both
  /// or neither do, the one with a `keys` folder.
  #[serde(default = "default_root_directory")]
  pub root_directory: PathBuf,

  /// The rate at which the system stats will be polled to update the cache.
  /// Options: see [Timelength].
  /// Default: `5-sec`
  #[serde(default = "default_stats_polling_rate")]
  pub stats_polling_rate: Timelength,

  /// The rate at which the container stats will be polled to update the cache.
  /// Options: see [Timelength].
  /// Default: `30-sec`
  #[serde(default = "default_container_stats_polling_rate")]
  pub container_stats_polling_rate: Timelength,

  /// Optional. Path to a file the agent maintains to reflect its connection status.
  ///
  /// The file is created (containing the connected Core hosts) once a Core connection
  /// is logged in, in either connection direction, and removed when the last connection drops.
  /// Any stale file is removed on startup. The agent Docker image uses this for its HEALTHCHECK.
  ///
  /// Default: none, no file is written.
  ///
  /// The agent image sets it through the environment
  /// (`PERIPHERY_HEALTH_FILE=/tmp/periphery-healthy`, which its
  /// HEALTHCHECK reads), which overrides a config file: change or
  /// disable it there (`PERIPHERY_HEALTH_FILE=`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub health_file: Option<PathBuf>,

  /// Logging configuration
  #[serde(default)]
  pub logging: LogConfig,

  /// Pretty-log (multi-line) the startup config
  /// for easier human readability.
  #[serde(default)]
  pub pretty_startup_config: bool,

  /// If non-empty, only includes specific mount paths in the disk report.
  #[serde(default)]
  pub include_disk_mounts: Vec<PathBuf>,

  /// Exclude specific mount paths in the disk report.
  #[serde(default)]
  pub exclude_disk_mounts: Vec<PathBuf>,
}

fn default_periphery_port() -> u16 {
  8120
}

fn default_periphery_bind_ip() -> String {
  "[::]".to_string()
}

/// The folder of a new install.
pub const ROOT_DIRECTORY: &str = "/etc/tegu";

/// The folder up to 2.4.
pub const OLD_ROOT_DIRECTORY: &str = "/etc/komodo";

/// Where the agent keeps its keys when nothing sets it.
pub fn default_root_directory() -> PathBuf {
  pick_root(Path::new(ROOT_DIRECTORY), Path::new(OLD_ROOT_DIRECTORY))
}

/// Why nobody can tell what is at `path`: no permission, or a link
/// which leads nowhere. None when it can be looked at, and when there
/// is nothing.
pub fn cannot_look_at(path: &Path) -> Option<std::io::Error> {
  let e = path.metadata().err()?;
  (e.kind() != std::io::ErrorKind::NotFound || path.is_symlink())
    .then_some(e)
}

/// `new`, unless only `old` exists, or both do and only `old` holds
/// the agent's own key (`keys/periphery.key`). Where both or neither
/// do, unless only `old` holds a `keys` folder. `old` is the folder of
/// an agent which came from 2.4 and never named it, as it was the
/// default. In another one it would make itself a new key, which Core
/// doesn't know, and trust the first Core which connects. A new folder
/// without its key is none it used: it may be there for something else,
/// eg. the backups of Core, or hold only the key of Core (`core.pq`)
/// which an agent in a container left. But an agent whose key is set
/// elsewhere has only the keys of Core in its folder.
///
/// What can't be looked at (no permission, a link to a disk which isn't
/// mounted) counts as existing, a folder as well as the keys in it and
/// the agent's own one: the agent then stops with an error about them,
/// instead of starting with other keys.
///
/// What can't be told: a folder which is the empty mount point of a
/// disk which isn't mounted. It looks like any other empty folder, so
/// with both there and no keys in either, `new` counts.
///
/// The installer has the same rule: `pick_directory` and `held_keys`
/// in scripts/setup-periphery.py.
fn pick_root(new: &Path, old: &Path) -> PathBuf {
  let exists =
    |path: &Path| path.is_dir() || cannot_look_at(path).is_some();
  // Whether it holds the agent's own key, then whether it holds a
  // `keys` folder.
  let held_keys = |root: &Path| {
    let unknown = |path: &Path| cannot_look_at(path).is_some();
    let keys = root.join("keys");
    let key = keys.join("periphery.key");
    if unknown(root) || unknown(&keys) {
      return (true, true);
    }
    let has_keys = keys.is_dir();
    (has_keys && (key.exists() || unknown(&key)), has_keys)
  };
  let use_old =
    exists(old) && (!exists(new) || held_keys(old) > held_keys(new));
  if use_old { old } else { new }.to_path_buf()
}

fn default_stats_polling_rate() -> Timelength {
  Timelength::FiveSeconds
}

fn default_container_stats_polling_rate() -> Timelength {
  Timelength::ThirtySeconds
}

fn default_ssl_enabled() -> bool {
  true
}

fn default_http_header_read_timeout_seconds() -> u64 {
  30
}

/// `allowed_ips`, trimmed entries (empty ones dropped), each an ip
/// address or subnet. One which isn't is an error naming it: left
/// out, the list could end up empty, which allows every ip.
fn allowed_ips<'de, D>(deserializer: D) -> Result<CidrSet, D::Error>
where
  D: serde::Deserializer<'de>,
{
  parse_allowed_ips(Vec::<String>::deserialize(deserializer)?)
}

/// The entries as mogh_request_ip's [CidrSet], which the request
/// guard matches the client ip against (IPv4-mapped IPv6 entries
/// and ips in their IPv4 form).
fn parse_allowed_ips<E: serde::de::Error>(
  entries: Vec<String>,
) -> Result<CidrSet, E> {
  entries
    .iter()
    .map(|entry| entry.trim())
    .filter(|entry| !entry.is_empty())
    .map(|entry| {
      // No double quotes: the config loader would redact
      // the entry as a possible secret.
      parse_cidr(entry).map_err(|_| {
        E::custom(format!(
          "Invalid 'allowed_ips' entry '{entry}'. Entries are ip addresses or subnets (CIDR), eg. 10.0.0.1 or 10.0.0.0/24"
        ))
      })
    })
    .collect()
}

impl Default for PeripheryConfig {
  fn default() -> Self {
    Self {
      private_key: None,
      onboarding_key: None,
      core_public_keys: None,
      core_addresses: Default::default(),
      core_tls_insecure_skip_verify: Default::default(),
      connect_as: Default::default(),
      server_enabled: Default::default(),
      port: default_periphery_port(),
      bind_ip: default_periphery_bind_ip(),
      root_directory: default_root_directory(),
      stats_polling_rate: default_stats_polling_rate(),
      container_stats_polling_rate:
        default_container_stats_polling_rate(),
      health_file: None,
      logging: Default::default(),
      pretty_startup_config: Default::default(),
      allowed_ips: Default::default(),
      include_disk_mounts: Default::default(),
      exclude_disk_mounts: Default::default(),
      ssl_enabled: default_ssl_enabled(),
      ssl_key_file: None,
      ssl_cert_file: None,
      http_header_read_timeout_seconds:
        default_http_header_read_timeout_seconds(),
    }
  }
}

impl PeripheryConfig {
  pub fn sanitized(&self) -> PeripheryConfig {
    PeripheryConfig {
      private_key: self.private_key.as_ref().map(|private_key| {
        if private_key.starts_with("file:") {
          private_key.clone()
        } else {
          empty_or_redacted(private_key)
        }
      }),
      onboarding_key: self
        .onboarding_key
        .as_ref()
        .map(|key| empty_or_redacted(key)),
      core_public_keys: self.core_public_keys.clone(),
      // Without the credentials an address may carry in its userinfo
      // or query (eg. one through an authenticating proxy,
      // `wss://user:token@tegu.example.com`).
      core_addresses: self
        .core_addresses
        .iter()
        .map(|address| mogh_logger::redact_url_credentials(address))
        .collect(),
      core_tls_insecure_skip_verify: self
        .core_tls_insecure_skip_verify,
      connect_as: self.connect_as.clone(),
      server_enabled: self.server_enabled,
      port: self.port,
      bind_ip: self.bind_ip.clone(),
      root_directory: self.root_directory.clone(),
      stats_polling_rate: self.stats_polling_rate,
      container_stats_polling_rate: self.container_stats_polling_rate,
      health_file: self.health_file.clone(),
      logging: logger::sanitized(&self.logging),
      pretty_startup_config: self.pretty_startup_config,
      allowed_ips: self.allowed_ips.clone(),
      include_disk_mounts: self.include_disk_mounts.clone(),
      exclude_disk_mounts: self.exclude_disk_mounts.clone(),
      ssl_enabled: self.ssl_enabled,
      ssl_key_file: self.ssl_key_file.clone(),
      ssl_cert_file: self.ssl_cert_file.clone(),
      http_header_read_timeout_seconds: self
        .http_header_read_timeout_seconds,
    }
  }

  /// If `server_enabled` is None, defaults based on
  /// whether there are any core_addresses defined.
  pub fn server_enabled(&self) -> bool {
    self
      .server_enabled
      .unwrap_or(self.core_addresses.is_empty())
  }

  /// The `core_public_keys` in use, see [Self::core_public_keys].
  pub fn core_public_keys_spec(&self) -> Option<Vec<String>> {
    // Return explicitly set public key spec.
    if let Some(public_keys) = self.core_public_keys.clone() {
      return Some(public_keys);
    };
    // Defaults to $root_directory/keys/core.pub, in both connection
    // directions: an inbound server without it would accept any key
    // as Core's. If it doesn't exist, the key of the first Core which
    // connects is written there.
    let path = format!(
      "file:{}",
      self.root_directory.join("keys/core.pub").display()
    );
    Some(vec![path])
  }

  pub fn ssl_key_file(&self) -> PathBuf {
    if let Some(dir) = &self.ssl_key_file {
      dir.into()
    } else {
      self.root_directory.join("ssl/key.pem")
    }
  }

  pub fn ssl_cert_file(&self) -> PathBuf {
    if let Some(dir) = &self.ssl_cert_file {
      dir.into()
    } else {
      self.root_directory.join("ssl/cert.pem")
    }
  }
}

impl mogh_server::ServerConfig for &PeripheryConfig {
  fn bind_ip(&self) -> &str {
    &self.bind_ip
  }
  fn port(&self) -> u16 {
    self.port
  }
  fn ssl_enabled(&self) -> bool {
    self.ssl_enabled
  }
  fn ssl_key_file(&self) -> &str {
    static SSL_KEY_FILE: OnceLock<String> = OnceLock::new();
    SSL_KEY_FILE.get_or_init(|| {
      PeripheryConfig::ssl_key_file(self)
        .into_os_string()
        .into_string()
        .expect("Invalid ssl key file path.")
    })
  }
  fn ssl_cert_file(&self) -> &str {
    static SSL_CERT_FILE: OnceLock<String> = OnceLock::new();
    SSL_CERT_FILE.get_or_init(|| {
      PeripheryConfig::ssl_cert_file(self)
        .into_os_string()
        .into_string()
        .expect("Invalid ssl cert file path.")
    })
  }
  /// `0` waits without a limit.
  fn header_read_timeout(&self) -> Option<std::time::Duration> {
    (self.http_header_read_timeout_seconds > 0).then(|| {
      std::time::Duration::from_secs(
        self.http_header_read_timeout_seconds,
      )
    })
  }
}

#[cfg(test)]
mod tests {
  use mogh_server::ServerConfig as _;

  use super::*;

  /// The startup log never shows the OTLP collector credentials.
  #[test]
  fn sanitized_config_redacts_the_otlp_credentials() {
    let config = PeripheryConfig {
      logging: LogConfig {
        otlp_endpoint: String::from(
          "https://123456:hunter2@otlp-gateway.grafana.net/otlp",
        ),
        ..Default::default()
      },
      ..Default::default()
    };
    let sanitized = config.sanitized();
    assert!(!format!("{sanitized:?}").contains("hunter2"));
  }

  /// The startup log never shows a credential written into a Core
  /// address (its userinfo or its query), and shows the addresses
  /// without as they are.
  #[test]
  fn sanitized_config_redacts_core_address_credentials() {
    let config = PeripheryConfig {
      core_addresses: vec![
        String::from("wss://ci:hunter2@tegu.example.com"),
        String::from("https://tegu.example.com?token=hunter3"),
        String::from("https://tegu.internal:9120"),
      ],
      ..Default::default()
    };
    let sanitized = config.sanitized();
    let logged = format!("{sanitized:?}");
    assert!(!logged.contains("hunter2"), "{logged}");
    assert!(!logged.contains("hunter3"), "{logged}");
    assert_eq!(
      sanitized.core_addresses,
      [
        "wss://##############@tegu.example.com/",
        "https://tegu.example.com/?##############",
        "https://tegu.internal:9120",
      ]
    );
  }

  #[test]
  fn header_read_timeout_defaults_to_30_seconds() {
    let config: PeripheryConfig =
      serde_json::from_value(serde_json::json!({})).unwrap();
    for config in [&config, &PeripheryConfig::default()] {
      assert_eq!(config.http_header_read_timeout_seconds, 30);
      assert_eq!(
        config.header_read_timeout(),
        Some(std::time::Duration::from_secs(30))
      );
    }
  }

  #[test]
  fn header_read_timeout_is_passed_to_the_server() {
    let config: PeripheryConfig =
      serde_json::from_value(serde_json::json!({
        "http_header_read_timeout_seconds": 0,
      }))
      .unwrap();
    // 0 waits without a limit.
    assert_eq!((&config).header_read_timeout(), None);
    assert_eq!(
      config.sanitized().http_header_read_timeout_seconds,
      0
    );
  }

  /// An entry which isn't an ip or subnet stops the agent, rather
  /// than being left out: the list could end up empty, allowing all.
  #[test]
  fn allowed_ips_entries_must_be_ips_or_subnets() {
    let config: PeripheryConfig =
      serde_json::from_value(serde_json::json!({
        "allowed_ips": [" 10.0.0.1", "10.0.0.0/24", "::1", ""],
      }))
      .unwrap();
    assert_eq!(
      config.allowed_ips,
      CidrSet::parse(["10.0.0.1", "10.0.0.0/24", "::1"]).unwrap()
    );
    for invalid in ["192.168.1.*", "10.0.0.0/33", "localhost"] {
      let e = serde_json::from_value::<PeripheryConfig>(
        serde_json::json!({ "allowed_ips": ["10.0.0.1", invalid] }),
      )
      .unwrap_err();
      assert!(e.to_string().contains(&format!("'{invalid}'")), "{e}");
    }
  }

  /// A client is matched in its IPv4 form, the entries too: an IPv4
  /// client connecting over IPv6 matches its IPv4 entry, an
  /// IPv4-mapped entry matches IPv4 clients.
  #[test]
  fn allowed_ips_match_ipv4_clients_in_either_form() {
    let config: PeripheryConfig =
      serde_json::from_value(serde_json::json!({
        "allowed_ips": ["10.0.0.1", "::ffff:192.168.0.0/112", "fd00::/8"],
      }))
      .unwrap();
    let allowed =
      |ip: &str| config.allowed_ips.contains(ip.parse().unwrap());
    assert!(allowed("10.0.0.1"));
    assert!(allowed("::ffff:10.0.0.1"));
    assert!(allowed("192.168.3.4"));
    assert!(allowed("::ffff:192.168.3.4"));
    assert!(allowed("fd00::1"));
    assert!(!allowed("10.0.0.2"));
    assert!(!allowed("::ffff:10.0.0.2"));
    assert!(!allowed("fe80::1"));
  }

  /// The folder of 2.4 is used as long as there is no new one: the
  /// agent's own key and the key of its Core are in it.
  #[test]
  fn the_root_directory_is_the_one_which_exists() {
    let dir = TestDir::new("pick_root");
    let new = dir.0.join("tegu");
    let old = dir.0.join("komodo");
    assert_eq!(pick_root(&new, &old), new, "none");
    // A file is no folder.
    std::fs::write(&old, "").unwrap();
    assert_eq!(pick_root(&new, &old), new, "a file");
    std::fs::remove_file(&old).unwrap();

    std::fs::create_dir(&old).unwrap();
    assert_eq!(pick_root(&new, &old), old, "old only");
    std::fs::write(&new, "").unwrap();
    assert_eq!(pick_root(&new, &old), old, "old, and a file");
    std::fs::remove_file(&new).unwrap();
    std::fs::create_dir(&new).unwrap();
    assert_eq!(pick_root(&new, &old), new, "both");
    std::fs::remove_dir(&old).unwrap();
    assert_eq!(pick_root(&new, &old), new, "new only");
  }

  /// With both folders there, the agent's own key decides, then the
  /// folder `keys`: somebody may have made an empty new one, eg. for
  /// the backups of Core, and an agent in a container leaves only the
  /// key of Core there (`core.pq`). The installer's tests have the same
  /// cases.
  #[test]
  fn the_root_directory_is_the_one_with_the_keys() {
    let dir = TestDir::new("pick_root_keys");
    // What is in the new and in the old one, and which one counts.
    // Without a file, "keys/" is only the folder.
    for (index, (in_new, in_old, new_counts)) in [
      ("", "", true),
      ("keys/", "", true),
      ("", "keys/", false),
      ("keys/", "keys/", true),
      ("keys/core.pq", "keys/periphery.key", false),
      ("keys/periphery.key", "keys/core.pq", true),
      ("keys/periphery.key", "keys/periphery.key", true),
      ("", "keys/periphery.key", false),
      ("keys/periphery.key", "", true),
      // The key of an agent may be set elsewhere.
      ("", "keys/core.pub", false),
      ("keys/core.pq", "keys/core.pub", true),
    ]
    .into_iter()
    .enumerate()
    {
      let case = dir.0.join(index.to_string());
      let new = case.join("tegu");
      let old = case.join("komodo");
      for (root, holds) in [(&new, in_new), (&old, in_old)] {
        std::fs::create_dir_all(root).unwrap();
        if !holds.is_empty() {
          std::fs::create_dir(root.join("keys")).unwrap();
        }
        if !holds.ends_with('/') && !holds.is_empty() {
          std::fs::write(root.join(holds), "").unwrap();
        }
      }
      let expected = if new_counts { &new } else { &old };
      assert_eq!(
        pick_root(&new, &old),
        *expected,
        "in the new one: {in_new:?}, in the old one: {in_old:?}"
      );
    }
  }

  /// Keys which can't be looked at count as there too, in either
  /// folder: the agent stops at them, instead of using other ones.
  #[test]
  fn keys_which_cannot_be_looked_at_count() {
    let dir = TestDir::new("pick_root_unknown_keys");
    let with_keys = dir.0.join("with_keys");
    std::fs::create_dir_all(with_keys.join("keys")).unwrap();
    std::fs::write(with_keys.join("keys/periphery.key"), "").unwrap();
    let empty = dir.0.join("empty");
    std::fs::create_dir(&empty).unwrap();
    // A link to itself can't be followed, by root neither.
    let unreadable = dir.0.join("unreadable");
    std::os::unix::fs::symlink(&unreadable, &unreadable).unwrap();
    let unreadable_keys = dir.0.join("unreadable_keys");
    std::fs::create_dir(&unreadable_keys).unwrap();
    let link = unreadable_keys.join("keys");
    std::os::unix::fs::symlink(&link, &link).unwrap();
    let unreadable_key = dir.0.join("unreadable_key");
    std::fs::create_dir_all(unreadable_key.join("keys")).unwrap();
    let link = unreadable_key.join("keys/periphery.key");
    std::os::unix::fs::symlink(&link, &link).unwrap();
    let only_pins = dir.0.join("only_pins");
    std::fs::create_dir_all(only_pins.join("keys")).unwrap();
    std::fs::write(only_pins.join("keys/core.pq"), "").unwrap();
    for unknown in [&unreadable, &unreadable_keys, &unreadable_key] {
      // The new one can't be read, the keys are in the old one.
      assert_eq!(pick_root(unknown, &with_keys), *unknown);
      // The old one can't be read, the new one is empty.
      assert_eq!(pick_root(&empty, unknown), *unknown);
      assert_eq!(pick_root(&only_pins, unknown), *unknown);
      assert_eq!(pick_root(&with_keys, unknown), with_keys);
    }
  }

  /// A folder the agent can't look at counts as there. It then fails
  /// on the keys in it, rather than start with new ones elsewhere,
  /// which Core doesn't know and which trust the first Core to come.
  #[test]
  fn a_root_directory_which_cannot_be_looked_at_counts() {
    let dir = TestDir::new("pick_root_unknown");
    let missing = dir.0.join("missing");
    // Looking below a file fails for root too, and not with "not found".
    std::fs::write(dir.0.join("file"), "").unwrap();
    let unknown = dir.0.join("file/folder");
    assert_eq!(pick_root(&missing, &unknown), unknown);
    assert_eq!(pick_root(&unknown, &missing), unknown);
    // A link to a disk which isn't mounted yet.
    let link = dir.0.join("link");
    std::os::unix::fs::symlink(dir.0.join("not-mounted"), &link)
      .unwrap();
    assert_eq!(pick_root(&missing, &link), link);
    // The keys may be on that disk, so an empty folder, or the keys in
    // the other one, don't take over.
    let empty = dir.0.join("empty");
    std::fs::create_dir(&empty).unwrap();
    assert_eq!(pick_root(&empty, &link), link);
    let with_keys = dir.0.join("with-keys");
    std::fs::create_dir_all(with_keys.join("keys")).unwrap();
    std::fs::write(with_keys.join("keys/periphery.key"), "").unwrap();
    assert_eq!(pick_root(&link, &with_keys), link);
    assert_eq!(pick_root(&with_keys, &link), with_keys);
    // Mounted, its own keys tell.
    std::fs::create_dir(dir.0.join("not-mounted")).unwrap();
    assert_eq!(pick_root(&missing, &link), link);
    assert_eq!(pick_root(&empty, &link), empty);
    std::fs::create_dir(link.join("keys")).unwrap();
    assert_eq!(pick_root(&empty, &link), link);
  }

  /// A temporary directory, removed on drop.
  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "tegu_client_periphery_test_{}_{name}",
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

  /// Without 'core_public_keys', Core's key is pinned at the default
  /// file in both directions: inbound too, where any client may
  /// connect, and with both directions enabled.
  #[test]
  fn core_public_keys_default_to_the_core_pub_pin() {
    let inbound = PeripheryConfig {
      root_directory: PathBuf::from("/root/of/the/agent"),
      ..Default::default()
    };
    let pin =
      vec![String::from("file:/root/of/the/agent/keys/core.pub")];
    assert!(inbound.server_enabled());
    assert_eq!(inbound.core_public_keys_spec(), Some(pin.clone()));
    let outbound = PeripheryConfig {
      core_addresses: vec![String::from("wss://tegu.example.com")],
      ..inbound.clone()
    };
    assert!(!outbound.server_enabled());
    assert_eq!(outbound.core_public_keys_spec(), Some(pin.clone()));
    let both = PeripheryConfig {
      server_enabled: Some(true),
      ..outbound.clone()
    };
    assert_eq!(both.core_public_keys_spec(), Some(pin));
    let configured = PeripheryConfig {
      core_public_keys: Some(vec![String::from(
        "file:/keys/core.pub",
      )]),
      ..both
    };
    assert_eq!(
      configured.core_public_keys_spec(),
      Some(vec![String::from("file:/keys/core.pub")])
    );
  }
}
