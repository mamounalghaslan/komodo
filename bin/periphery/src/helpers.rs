use std::{
  net::IpAddr, str::FromStr as _, sync::OnceLock, time::Duration,
};

use anyhow::Context;
use command::{CommandOptions, run_standard_command};
use komodo_client::entities::SearchCombinator;
use shell_escape::unix::escape;

use crate::config::periphery_config;

// ============
//  Formatting
// ============

/// The `grep` a log search pipes the log into.
///
/// The pattern goes behind `-e`. The terms are the caller's text,
/// and quoting doesn't stop a pattern beginning with `-` from being
/// parsed as grep options: `-rIetoken` made grep search Periphery's
/// working directory recursively (its config and keys on a user
/// install) instead of the piped log, `-f<file>` read the patterns
/// from a file. Behind `-e` it is always the pattern.
pub fn format_log_grep(
  terms: &[String],
  combinator: SearchCombinator,
  invert: bool,
) -> String {
  let maybe_invert = if invert { " -v" } else { Default::default() };
  match combinator {
    SearchCombinator::Or => {
      format!(
        "grep{maybe_invert} -E -e {}",
        escape(terms.join("|").into())
      )
    }
    SearchCombinator::And => {
      format!(
        "grep{maybe_invert} -P -e {}",
        escape(format!("^(?=.*{})", terms.join(")(?=.*")).into())
      )
    }
  }
}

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

  let key_path = ssl_key_file.display();
  let cert_path = ssl_cert_file.display();

  let command = format!(
    "openssl req -x509 -newkey rsa:4096 -keyout {key_path} -out {cert_path} -sha256 -days 3650 -nodes -subj \"/C=XX/CN=periphery\""
  );
  let log =
    run_standard_command(&command, CommandOptions::default()).await;

  if log.success() {
    info!("✅ SSL Certs generated");
  } else {
    panic!(
      "🚨 Failed to generate SSL Certs | stdout: {} | stderr: {}",
      log.stdout, log.stderr
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Search terms beginning with `-` are the pattern, in both
  /// combinators and inverted or not: grep gets exactly `-E` / `-P`,
  /// maybe `-v`, `-e` and the pattern, never a term as an option.
  #[test]
  fn log_grep_terms_are_never_options() {
    for terms in [
      vec![String::from("-rIetoken")],
      vec![String::from("--verbose")],
      vec![String::from("-f/etc/passwd")],
      vec![String::from("-r"), String::from("-e.")],
    ] {
      for combinator in [SearchCombinator::Or, SearchCombinator::And]
      {
        for invert in [false, true] {
          let grep = format_log_grep(&terms, combinator, invert);
          let args = shlex::split(&grep).unwrap();
          let mut expected = vec!["grep"];
          if invert {
            expected.push("-v");
          }
          expected.push(match combinator {
            SearchCombinator::Or => "-E",
            SearchCombinator::And => "-P",
          });
          expected.push("-e");
          assert_eq!(args[..args.len() - 1], expected, "{grep}");
          let pattern = args.last().unwrap();
          for term in &terms {
            assert!(pattern.contains(term.as_str()), "{grep}");
          }
        }
      }
    }
  }

  /// The built grep searches the piped log, not the working
  /// directory: run in a directory holding a file with the term (as
  /// Periphery's working directory holds its config and keys on a
  /// user install), only the matching piped line comes back.
  #[tokio::test]
  async fn log_grep_searches_only_the_piped_log() {
    let dir = std::env::temp_dir()
      .join(format!("komodo-log-grep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(
      dir.join("sub").join("periphery.config.toml"),
      "token = \"ghp_secret\"\n-rIetoken -f/etc/passwd\n",
    )
    .unwrap();
    let log = "a log line\nthe -rIetoken line\nanother line\n";
    for (terms, combinator, expected) in [
      (
        vec![String::from("-rIetoken")],
        SearchCombinator::Or,
        "the -rIetoken line\n",
      ),
      (
        vec![String::from("-rIe"), String::from("token")],
        SearchCombinator::And,
        "the -rIetoken line\n",
      ),
      (
        vec![String::from("-rIe.")],
        SearchCombinator::Or,
        "the -rIetoken line\n",
      ),
      (
        vec![String::from("-f/etc/passwd")],
        SearchCombinator::Or,
        "",
      ),
    ] {
      let grep = format_log_grep(&terms, combinator, false);
      let out = command::run_shell_command(
        &format!(
          "cd {} && printf '%s' {} | {grep}",
          dir.display(),
          escape(log.into())
        ),
        CommandOptions::default(),
      )
      .await;
      assert_eq!(out.stdout, expected, "{grep}: {out:?}");
      assert!(!out.stdout.contains("ghp_secret"), "{grep}");
    }
    let _ = std::fs::remove_dir_all(&dir);
  }
}
