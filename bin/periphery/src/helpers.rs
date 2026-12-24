use std::{
  net::IpAddr, str::FromStr as _, sync::OnceLock, time::Duration,
};

use anyhow::Context;

use crate::config::periphery_config;

// ====================
//  Public IP over DNS
// ====================

type OpenDNSResolver = hickory_resolver::TokioResolver;

fn opendns_resolver() -> &'static OpenDNSResolver {
  static OPENDNS_RESOLVER: OnceLock<OpenDNSResolver> =
    OnceLock::new();
  OPENDNS_RESOLVER.get_or_init(|| {
    // OpenDNS resolver ipv4s.
    let name_servers = [
      IpAddr::from_str("208.67.220.220").unwrap(),
      IpAddr::from_str("208.67.222.222").unwrap(),
    ]
    .into_iter()
    .map(hickory_resolver::config::NameServerConfig::udp_and_tcp)
    .collect();

    hickory_resolver::Resolver::builder_with_config(
      hickory_resolver::config::ResolverConfig::from_parts(
        None,
        vec![],
        name_servers,
      ),
      hickory_resolver::net::runtime::TokioRuntimeProvider::default(),
    )
    .build()
    .expect("Failed to build OpenDNS resolver")
  })
}

/// Includes 1s timeout
pub async fn resolve_host_public_ip() -> anyhow::Result<String> {
  tokio::time::timeout(Duration::from_secs(1), async {
    opendns_resolver()
      .lookup_ip("myip.opendns.com.")
      .await
      .context(
        "Failed to query OpenDNS resolvers for host public IP",
      )?
      .iter()
      .map(|ip| ip.to_string())
      .next()
      .context("OpenDNS call for public IP didn't return anything")
  })
  .await
  .context("OpenDNS call for public IP timed out")
  .flatten()
}

// =====
//  SSL
// =====

pub async fn ensure_ssl_certs() {
  let config = periphery_config();
  if !config.ssl_cert_file().is_file()
    || !config.ssl_key_file().is_file()
  {
    generate_self_signed_ssl_certs().await
  }
}

#[instrument("GenerateSslCerts")]
async fn generate_self_signed_ssl_certs() {
  info!("Generating certs...");

  let config = periphery_config();

  let ssl_key_file = config.ssl_key_file();
  let ssl_cert_file = config.ssl_cert_file();

  // ensure cert folders exist
  if let Some(parent) = ssl_key_file.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  if let Some(parent) = ssl_cert_file.parent() {
    let _ = std::fs::create_dir_all(parent);
  }

  let output = tokio::process::Command::new("openssl")
    .args(["req", "-x509", "-newkey", "rsa:4096", "-sha256"])
    .args(["-days", "3650", "-nodes", "-subj", "/C=XX/CN=periphery"])
    .arg("-keyout")
    .arg(ssl_key_file)
    .arg("-out")
    .arg(ssl_cert_file)
    .stdin(std::process::Stdio::null())
    .output()
    .await
    .expect(
      "🚨 Failed to generate SSL Certs | Could not run openssl",
    );

  if output.status.success() {
    info!("✅ SSL Certs generated");
  } else {
    panic!(
      "🚨 Failed to generate SSL Certs | {}",
      String::from_utf8_lossy(&output.stderr)
    );
  }
}
