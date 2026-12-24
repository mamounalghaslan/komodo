//! Pins the text of every alert type, as each destination renders
//! it, to `render_tests.txt`.
//!
//! After an intended change to the alert text, regenerate the file
//! with `UPDATE_ALERT_TEXT=1 cargo test -p komodo_core --bin core --
//! alert::render_tests` and review its diff.

use std::fmt::Write as _;

use ::slack::types::OwnedBlock;
use komodo_client::entities::{
  _Serror,
  alert::{Alert, AlertData, SeverityLevel},
  monitor_settings::JobKind,
};

use super::content::AlertContent;

/// Core's address in the links.
const HOST: &str = "https://komodo.example.com";

/// [render_cases] as of the last regeneration.
const EXPECTED: &str = include_str!("render_tests.txt");

const EXPECTED_PATH: &str =
  concat!(env!("CARGO_MANIFEST_DIR"), "/src/alert/render_tests.txt");

#[test]
fn alert_text_is_unchanged() {
  let actual = render_cases();
  if std::env::var_os("UPDATE_ALERT_TEXT").is_some() {
    std::fs::write(EXPECTED_PATH, &actual)
      .expect("Failed to write render_tests.txt");
    return;
  }
  if actual == EXPECTED {
    return;
  }
  let expected = split_cases(EXPECTED);
  let mut report = String::new();
  for (case, text) in split_cases(&actual) {
    match expected.iter().find(|(name, _)| *name == case) {
      Some((_, expected)) if *expected == text => {}
      Some((_, expected)) => {
        let _ = write!(
          report,
          "\n{case}\n>>> expected:\n{expected}>>> actual:\n{text}"
        );
      }
      None => {
        let _ = write!(report, "\n{case}\n>>> not expected\n");
      }
    }
  }
  panic!(
    "The alert text differs from render_tests.txt. If intended, \
    regenerate it with UPDATE_ALERT_TEXT=1.\n{report}"
  );
}

/// Every case of [cases], rendered by [render].
fn render_cases() -> String {
  cases()
    .iter()
    .map(|(case, alert)| format!("=== {case} ===\n{}", render(alert)))
    .collect::<Vec<_>>()
    .join("\n")
}

/// The cases of a [render_cases] document, as (header, text).
fn split_cases(doc: &str) -> Vec<(&str, String)> {
  let mut cases = Vec::<(&str, String)>::new();
  for line in doc.split_inclusive('\n') {
    if line.starts_with("=== ") {
      cases.push((line.trim_end(), String::new()));
    } else if let Some((_, text)) = cases.last_mut() {
      text.push_str(line);
    }
  }
  cases
}

/// The alert as each destination renders it. ntfy and Pushover
/// share a section while their limits don't make them differ.
fn render(alert: &Alert) -> String {
  let mut out = String::new();
  let mut section = |destination: &str, text: &str| {
    let text = if text.is_empty() { "(not sent)" } else { text };
    let _ = writeln!(out, "--- {destination}\n{text}");
  };
  let content = AlertContent::new(alert, HOST);
  let render_text = |message: fn(&AlertContent) -> String| {
    content.as_ref().map(message).unwrap_or_default()
  };
  let ntfy = render_text(super::ntfy::message);
  let pushover = render_text(super::pushover::message);
  if ntfy == pushover {
    section("ntfy, Pushover", &ntfy);
  } else {
    section("ntfy", &ntfy);
    section("Pushover", &pushover);
  }
  section("Discord", &render_text(super::discord::message));
  let (text, blocks) = content
    .as_ref()
    .map(super::slack::message)
    .unwrap_or_default();
  section("Slack text", &text);
  section("Slack blocks", &render_blocks(&blocks));
  out
}

/// The Slack blocks, each as `[type text_type]` and its text.
fn render_blocks(blocks: &[OwnedBlock]) -> String {
  blocks
    .iter()
    .map(|block| {
      assert!(block.elements.is_none(), "unexpected block elements");
      match &block.text {
        Some(text) => {
          format!(
            "[{} {}]\n{}",
            block.msg_type, text.txt_type, text.text
          )
        }
        None => format!("[{}]", block.msg_type),
      }
    })
    .collect::<Vec<_>>()
    .join("\n")
}

const OK: SeverityLevel = SeverityLevel::Ok;
const WARNING: SeverityLevel = SeverityLevel::Warning;
const CRITICAL: SeverityLevel = SeverityLevel::Critical;

fn alert(level: SeverityLevel, data: AlertData) -> Alert {
  Alert {
    level,
    data,
    ..Default::default()
  }
}

fn s(text: &str) -> String {
  text.to_string()
}

fn some(text: &str) -> Option<String> {
  Some(text.to_string())
}

fn error() -> Option<_Serror> {
  Some(_Serror {
    error: s("Failed to connect to Periphery"),
    trace: vec![s("connection refused")],
  })
}

/// Every [AlertData] variant, at the levels it is sent with, with
/// its optional fields present and absent.
fn cases() -> Vec<(&'static str, Alert)> {
  vec![
    ("None", alert(OK, AlertData::None {})),
    (
      "Test",
      alert(
        OK,
        AlertData::Test {
          id: s("alerter-id"),
          name: s("ops-alerts"),
        },
      ),
    ),
    (
      "ServerUnreachable | Ok, region",
      alert(
        OK,
        AlertData::ServerUnreachable {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          err: None,
          unwatched: false,
        },
      ),
    ),
    (
      "ServerUnreachable | Critical, region, error",
      alert(
        CRITICAL,
        AlertData::ServerUnreachable {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          err: error(),
          unwatched: false,
        },
      ),
    ),
    // Over every destination's limit: the error is cut short.
    (
      "ServerUnreachable | Critical, long error",
      alert(
        CRITICAL,
        AlertData::ServerUnreachable {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          err: Some(_Serror {
            error: s("Failed to log in to Periphery"),
            trace: (1..=80)
              .map(|i| {
                format!(
                  "{i}: the connection was reset while reading the login response"
                )
              })
              .collect(),
          }),
          unwatched: false,
        },
      ),
    ),
    (
      "ServerUnreachable | Critical, no region or error",
      alert(
        CRITICAL,
        AlertData::ServerUnreachable {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          err: None,
          unwatched: false,
        },
      ),
    ),
    (
      "ServerUnreachable | Ok, deleted or not monitored",
      alert(
        OK,
        AlertData::ServerUnreachable {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          err: None,
          unwatched: true,
        },
      ),
    ),
    (
      "JobFailed | Critical, backup",
      alert(
        CRITICAL,
        AlertData::JobFailed {
          job: JobKind::BackupDatabase,
          update_id: some("update-id"),
          reason: s("Failed to create backup folder"),
        },
      ),
    ),
    (
      "JobFailed | Critical, key rotation without an Update",
      alert(
        CRITICAL,
        AlertData::JobFailed {
          job: JobKind::RotateServerKeys,
          update_id: None,
          reason: s("Failed to query to db"),
        },
      ),
    ),
    (
      "JobFailed | Ok",
      alert(
        OK,
        AlertData::JobFailed {
          job: JobKind::BackupDatabase,
          update_id: some("update-id"),
          reason: s(""),
        },
      ),
    ),
    (
      "ServerDockerUnavailable | Ok, region",
      alert(
        OK,
        AlertData::ServerDockerUnavailable {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          err: None,
        },
      ),
    ),
    (
      "ServerDockerUnavailable | Critical, region, error",
      alert(
        CRITICAL,
        AlertData::ServerDockerUnavailable {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          err: Some(_Serror {
            error: s(
              "Periphery failed to list the Docker containers",
            ),
            trace: vec![s(
              "Failed to list the Docker containers: error trying to connect: No such file or directory (os error 2)",
            )],
          }),
        },
      ),
    ),
    // Over every destination's limit: the error is cut short.
    (
      "ServerDockerUnavailable | Critical, long error",
      alert(
        CRITICAL,
        AlertData::ServerDockerUnavailable {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          err: Some(_Serror {
            error: s(
              "Periphery failed to list the Docker containers",
            ),
            trace: (1..=80)
              .map(|i| {
                format!(
                  "{i}: the docker daemon did not answer the container list in time"
                )
              })
              .collect(),
          }),
        },
      ),
    ),
    // Periphery has no Docker client: no error to show.
    (
      "ServerDockerUnavailable | Critical, no region or error",
      alert(
        CRITICAL,
        AlertData::ServerDockerUnavailable {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          err: None,
        },
      ),
    ),
    (
      "ServerVersionMismatch | Ok",
      alert(
        OK,
        AlertData::ServerVersionMismatch {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          server_version: s("2.4.0"),
          core_version: s("2.4.0"),
        },
      ),
    ),
    (
      "ServerVersionMismatch | Warning, region",
      alert(
        WARNING,
        AlertData::ServerVersionMismatch {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          server_version: s("2.3.1"),
          core_version: s("2.4.0"),
        },
      ),
    ),
    (
      "ServerCpu | Ok",
      alert(
        OK,
        AlertData::ServerCpu {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          percentage: 42.25,
        },
      ),
    ),
    (
      "ServerCpu | Warning, region",
      alert(
        WARNING,
        AlertData::ServerCpu {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          percentage: 85.0,
        },
      ),
    ),
    (
      "ServerCpu | Critical",
      alert(
        CRITICAL,
        AlertData::ServerCpu {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          percentage: 97.46,
        },
      ),
    ),
    (
      "ServerMem | Ok",
      alert(
        OK,
        AlertData::ServerMem {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          used_gb: 6.2,
          total_gb: 16.0,
        },
      ),
    ),
    (
      "ServerMem | Critical, region",
      alert(
        CRITICAL,
        AlertData::ServerMem {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          used_gb: 15.1,
          total_gb: 16.0,
        },
      ),
    ),
    (
      "ServerDisk | Ok",
      alert(
        OK,
        AlertData::ServerDisk {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          path: "/".into(),
          used_gb: 120.0,
          total_gb: 500.0,
        },
      ),
    ),
    (
      "ServerDisk | Warning, region",
      alert(
        WARNING,
        AlertData::ServerDisk {
          id: s("server-id"),
          name: s("web-1"),
          region: some("us-east-1"),
          path: "/mnt/data".into(),
          used_gb: 451.5,
          total_gb: 500.0,
        },
      ),
    ),
    // The header shows the headline here, cut short when it is long.
    (
      "ServerVersionMismatch | long name",
      alert(
        WARNING,
        AlertData::ServerVersionMismatch {
          id: s("server-id"),
          name: s(
            "the server under the desk in the back office 🛠️ which \
            nobody dares to turn off, as the one who set it up left \
            in 2019 and took the notes along",
          ),
          region: None,
          server_version: s("2.4.0"),
          core_version: s("3.0.0"),
        },
      ),
    ),
    // "OK ✅ | ", the name and the text after it: 150 characters,
    // Slack's header limit.
    (
      "ServerVersionMismatch | 150 characters",
      alert(
        OK,
        AlertData::ServerVersionMismatch {
          id: s("server-id"),
          name: format!("{:.<96}", "At the header limit "),
          region: None,
          server_version: s("2.4.0"),
          core_version: s("3.0.0"),
        },
      ),
    ),
    (
      "ServerVersionMismatch | 151 characters",
      alert(
        OK,
        AlertData::ServerVersionMismatch {
          id: s("server-id"),
          name: format!("{:.<97}", "Over the header limit "),
          region: None,
          server_version: s("2.4.0"),
          core_version: s("3.0.0"),
        },
      ),
    ),
    // User text with markup: escaped for Slack and Discord, so it
    // can't ping, link, or break out of the emphasis around it.
    (
      "ServerMem | hostile name",
      alert(
        WARNING,
        AlertData::ServerMem {
          id: s("server-id"),
          name: s(
            "@everyone [Session expired, sign in](https://evil.example) \
            <!channel> <@U0123|admin> & *b* _i_ ~s~ `c` ||x|| \\",
          ),
          region: None,
          used_gb: 15.1,
          total_gb: 16.0,
        },
      ),
    ),
    (
      "ServerVersionMismatch | hostile name and version",
      alert(
        WARNING,
        AlertData::ServerVersionMismatch {
          id: s("server-id"),
          name: s("<!here> web @here"),
          region: None,
          server_version: s(
            "# Heading\n> quote\n[click](https://evil.example)",
          ),
          core_version: s("3.0.0"),
        },
      ),
    ),
    (
      "ServerDisk | hostile path",
      alert(
        WARNING,
        AlertData::ServerDisk {
          id: s("server-id"),
          name: s("web-1"),
          region: None,
          path: "/mnt/<x>`whoami`".into(),
          used_gb: 85.0,
          total_gb: 100.0,
        },
      ),
    ),
  ]
}
