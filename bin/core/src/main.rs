#![recursion_limit = "256"]

#[macro_use]
extern crate tracing;

use anyhow::{Context as _, anyhow};
use clap::Parser as _;
use mogh_server::axum_server::Handle;
use tegu_client::entities::logger::LOG_APP;
use tracing::Instrument;

use crate::config::{core_config, core_keys};

mod alert;
mod api;
mod auth;
mod backup;
mod config;
mod connection;
mod disk;
mod encryption;
mod helpers;
mod jobs;
mod monitor;
mod network;
mod periphery;
mod recovery;
mod resource;
mod startup;
mod state;

/// The addresses which only stand for one, in our config file and in
/// the ones up to 2.4, which an install may still have.
const EXAMPLE_HOSTS: [&str; 3] = [
  "https://tegu.example.com",
  "https://komodo.example.com",
  "https://example.komodo.com",
];

async fn app() -> anyhow::Result<()> {
  let config = core_config();
  mogh_logger::init(config.logging.with_app(LOG_APP))?;

  let startup_span = info_span!("CoreStartup");

  async {
    info!("Tegu Core version: v{}", env!("CARGO_PKG_VERSION"));

    match (
      config.pretty_startup_config,
      config.unsafe_unsanitized_startup_config,
    ) {
      (true, true) => info!("{:#?}", config),
      (true, false) => info!("{:#?}", config.sanitized()),
      (false, true) => info!("{:?}", config),
      (false, false) => info!("{:?}", config.sanitized()),
    }
    // Loaded before the logger (the config sets it up).
    config::log_unknown_config_keys();
    config::log_removed_variables();
    if let Some(note) = config::backup_settings_note() {
      warn!("{note}");
    }

    // Zero max attempts would refuse every authentication attempt,
    // locking the instance out. A zero window turns the limiter off
    // while the config says it is on: warned about.
    if let Some(warning) = auth::check_auth_rate_limit(
      config.auth_rate_limit_disabled,
      config.auth_rate_limit_max_attempts,
      config.auth_rate_limit_window_seconds,
    )
    .context("[FATAL] Invalid 'auth_rate_limit_max_attempts' config")?
    {
      warn!("{warning}");
    }

    // The session store would hold a single session,
    // so logins in progress would push each other out.
    if config.max_sessions < 1 {
      return Err(anyhow::Error::msg(
        "[FATAL] Invalid 'max_sessions' config: must be at least 1",
      ));
    }

    // Init the key pair. Will crash if invalid private key here.
    let _ = core_keys();
    resolve_interrupted_core_key_rotation();
    // A key file from before v2.4 gets its post-quantum key.
    config::add_core_post_quantum_key();
    // With the fingerprint of the post-quantum key behind it: the
    // form to give an agent's 'core_public_keys'.
    info!("Public Key: {}", config::core_public_key());

    // The session cookie ('Secure' for an https host) and passkeys
    // go by 'host'.
    if EXAMPLE_HOSTS.contains(&config.host.as_str()) {
      warn!(
        "'host' (TEGU_HOST) is set to the example placeholder value. Set it to the url users open Tegu at, scheme included (eg. 'http://192.168.1.10:9120'), or logins with 2fa or passkeys fail."
      );
    }

    rustls::crypto::aws_lc_rs::default_provider()
      .install_default()
      .map_err(|e| anyhow!("[FATAL] Failed to install default crypto provider | {e:?}"))?;

    // A 'jwt_secret' under 32 bytes stops Core here, and the
    // example one is logged about.
    auth::check_jwt_provider()
      .context("[FATAL] Invalid 'jwt_secret'")?;

    // Init db_client check to crash on db init failure
    state::init_db_client().await;
    // Must run before anything reads or writes encrypted values.
    encryption::init()
      .await
      .context("[FATAL] Failed to initialize database encryption")?;
    // Must run before anything reads servers, alerters or the jobs.
    // After the encryption, which the summary it writes needs.
    startup::upgrade_to_v3()
      .await
      .context("[FATAL] Failed to upgrade the database")?;
    // Run after db connection.
    startup::on_startup().await;

    // Spawn background tasks
    monitor::spawn_monitoring_loop();
    helpers::all_resources::spawn_all_resources_cache_refresh_loop();
    jobs::spawn_jobs();
    helpers::prune::spawn_prune_loop();

    anyhow::Ok(())
  }
  .instrument(startup_span)
  .await?;

  let handle = Handle::new();
  tokio::spawn({
    // The texts of the Updates stored in plaintext (before 2.4) or
    // still encrypted with a previous key: encrypted with the current
    // key in the background, once Core is up. The Updates which
    // 'keep_updates_for_days' prunes go first.
    let handle = handle.clone();
    async move {
      handle.listening().await;
      helpers::prune::prune_updates_on_startup().await;
      encryption::spawn_update_pass();
    }
  });

  mogh_server::serve_app(api::app(), config, handle).await
}

fn main() -> anyhow::Result<()> {
  dotenvy::dotenv().ok();
  // Before the config, so `--help` works without one.
  let cli = recovery::Cli::parse();
  // The config loads with blocking I/O (a `cicada:` source fetches it
  // with a blocking http client), which must not run on the async
  // runtime: loaded here, before it starts.
  let _ = core_config();
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()?;
  match cli.command {
    None => runtime.block_on(run()),
    Some(command) => runtime.block_on(async {
      let res = recovery::run(command).await;
      flush_traces().await;
      res
    }),
  }
}

/// Resolves a Core key rotation (RotateCoreKeys) a restart
/// interrupted: Core runs on whichever key its key file holds, which
/// every agent accepts (see [helpers::core_key_rotation]).
fn resolve_interrupted_core_key_rotation() {
  use helpers::core_key_rotation::{
    interrupted_rotation_warning, resolve_interrupted_rotation,
  };
  let keys = core_keys();
  let found = resolve_interrupted_rotation(keys);
  if let Some(warning) = interrupted_rotation_warning(keys, found) {
    warn!("{warning}");
  }
}

async fn run() -> anyhow::Result<()> {
  let mut term_signal = tokio::signal::unix::signal(
    tokio::signal::unix::SignalKind::terminate(),
  )?;
  let res = tokio::select! {
    res = tokio::spawn(app()) => res.map_err(Into::into).and_then(|res| res),
    _ = term_signal.recv() => Ok(()),
  };
  flush_traces().await;
  res
}

/// Exports the spans still queued for the OTLP endpoint before the
/// process exits ([mogh_logger::shutdown], a no-op without one):
/// the exporter sends in batches, and whatever is queued at exit is
/// lost otherwise. It blocks, so it runs off the async runtime.
async fn flush_traces() {
  match tokio::task::spawn_blocking(mogh_logger::shutdown).await {
    Ok(Ok(())) => {}
    Ok(Err(e)) => warn!("Failed to flush traces | {e:#}"),
    Err(e) => warn!("Failed to flush traces | {e:?}"),
  }
}

#[cfg(test)]
mod tests {
  use tegu_client::entities::config::core::CoreConfig;

  use super::*;

  /// Core warns about each address an install may have been given as
  /// an example: the default of 'host' and the one in compose/core.env.
  #[test]
  fn example_hosts_holds_the_ones_we_ship() {
    let in_core_env = include_str!("../../../compose/core.env")
      .lines()
      .find_map(|line| line.strip_prefix("TEGU_HOST="))
      .expect("no TEGU_HOST in compose/core.env");
    for host in [&CoreConfig::default().host, in_core_env] {
      assert!(EXAMPLE_HOSTS.contains(&host), "{host}");
    }
  }
}
