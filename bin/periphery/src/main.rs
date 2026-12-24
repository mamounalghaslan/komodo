use anyhow::anyhow;
use futures_util::{StreamExt, stream::FuturesUnordered};
use tegu_client::entities::{
  config::periphery::Command, logger::LOG_APP,
};
use tokio::task::JoinHandle;
use tracing::Instrument;

use crate::{
  config::periphery_args,
  keys::{core_public_keys, periphery_keys},
};

#[macro_use]
extern crate tracing;

mod api;
mod config;
mod connection;
mod disk;
mod docker;
mod health;
mod helpers;
mod keys;
mod state;
mod stats;
#[cfg(test)]
mod test_dir;

async fn app() -> anyhow::Result<()> {
  let config = config::periphery_config();
  mogh_logger::init(config.logging.with_app(LOG_APP))?;

  let startup_span = info_span!("PeripheryStartup");

  let handles = async {
    info!("Tegu agent version: v{}", env!("CARGO_PKG_VERSION"));

    if config.pretty_startup_config {
      info!("{:#?}", config.sanitized());
    } else {
      info!("{:?}", config.sanitized());
    }
    // Loaded before the logger (the config sets it up).
    config::log_unknown_config_keys();
    config::log_removed_variables();
    // Before the keys: an error about them names a file in it.
    config::log_root_directory();
    config::check_root_directory(&config.root_directory)?;

    // Init + log public key. Will crash if invalid private key here.
    let keys = periphery_keys();
    // A key file from before v2.4 gets its post-quantum key.
    keys::add_post_quantum_key(keys);
    // With the fingerprint of the post-quantum key behind it: the
    // form Core shows for the Server once it pinned both.
    match keys::hybrid_public_key(&keys.load()) {
      Ok(public_key) => info!("Public Key: {public_key}"),
      Err(e) => {
        warn!("{e:#}");
        info!("Public Key: {}", keys.load().public);
      }
    }

    // Init core public keys. Will crash if invalid core public keys here.
    core_public_keys();

    // Clear any stale health file before connections are made.
    health::init().await;

    rustls::crypto::aws_lc_rs::default_provider()
      .install_default()
      .expect("Failed to install default crypto provider");

    stats::spawn_polling_thread();
    docker::stats::spawn_polling_thread();

    let handles = FuturesUnordered::new();

    // Spawn client side connections
    if !config.core_addresses.is_empty() && config.connect_as.is_empty()
    {
      warn!(
        "'core_addresses' are defined for outbound connection, but missing 'connect_as' (PERIPHERY_CONNECT_AS)."
      );
    } else {
      for address in &config.core_addresses {
        match connection::client::handler(address).await {
          Ok(handle) => handles.push(handle),
          Err(e) => {
            error!("Failed to start outbound connection to {address} | {e:#}");
          }
        }
      }
    }

    // Spawn server connection handler.
    if config.server_enabled() {
      match connection::server::run().await {
        Ok(handle) => handles.push(handle),
        Err(e) => {
          error!("Failed to run inbound connection server | {e:#}");
        }
      }
    }

    anyhow::Ok(handles)
  }.instrument(startup_span).await;

  Err(connections_ended(handles?).await)
}

/// Waits until no connection to a Core, nor the server for them, is
/// left. That is always an error: no Core reaches this agent
/// anymore, and systemd only starts it again after an error.
async fn connections_ended(
  mut handles: FuturesUnordered<JoinHandle<anyhow::Result<()>>>,
) -> anyhow::Error {
  while let Some(res) = handles.next().await {
    match res {
      Ok(Err(e)) => {
        error!("CONNECTION ERROR: {e:#}");
      }
      Err(e) => {
        error!("SPAWN ERROR: {e:#}");
      }
      Ok(Ok(())) => {}
    }
  }
  anyhow!(
    "The agent neither connects to a Core nor listens for one, see the errors above"
  )
}

fn main() -> anyhow::Result<()> {
  dotenvy::dotenv().ok();
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()?;
  // Handle `periphery key gen` and `periphery key compute [file:<path> | -]`
  // (compute reads the private key from stdin by default).
  if let Some(Command::Key { command }) = &periphery_args().command {
    return runtime.block_on(mogh_pki::cli::handle(
      command,
      mogh_pki::PkiKind::Mutual,
    ));
  }
  // The config loads with blocking I/O (a `cicada:` source fetches it
  // with a blocking http client), which must not run on the async
  // runtime: loaded here, outside of it.
  let _ = config::periphery_config();
  runtime.block_on(run())
}

async fn run() -> anyhow::Result<()> {
  let mut term_signal = tokio::signal::unix::signal(
    tokio::signal::unix::SignalKind::terminate(),
  )?;
  let res = tokio::select! {
    res = tokio::spawn(app()) => res.map_err(Into::into).and_then(|res| res),
    _ = term_signal.recv() => {
      info!("Shutting down");
      Ok(())
    },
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
  use tegu_client::entities::config::periphery::PeripheryConfig;

  use super::*;

  /// One which only listens, on a port which is taken.
  #[tokio::test]
  async fn a_server_which_cannot_listen_is_an_error() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap();
    let config = PeripheryConfig {
      bind_ip: address.ip().to_string(),
      port: address.port(),
      ssl_enabled: false,
      ..Default::default()
    };
    // The one connection::server::run starts.
    let handles =
      FuturesUnordered::from_iter([tokio::spawn(async move {
        mogh_server::serve_app(axum::Router::new(), &config, None)
          .await
      })]);
    let e = connections_ended(handles).await;
    assert!(e.to_string().contains("nor listens"), "{e}");
  }
}
