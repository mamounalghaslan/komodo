//! The log of a container, read through the Docker API.

use std::{pin::pin, time::Duration};

use anyhow::{Context, anyhow};
use bollard::{container::LogOutput, query_parameters::LogsOptions};
use futures_util::TryStreamExt as _;
use komodo_client::entities::{
  SearchCombinator, komodo_timestamp, update::Log,
};
use periphery_client::api::container::{
  GetContainerLog, GetContainerLogSearch,
};
use regex::bytes::Regex;

use super::{DockerClient, capture::Capture, url_path_name};

/// How long Docker has to send a log.
const TIME_LIMIT: Duration = Duration::from_secs(10);

/// How many of the last lines a search looks through.
const SEARCHED_LINES: u64 = 5000;

impl DockerClient {
  /// The last lines a container wrote. A log which can't be read (eg.
  /// the container is gone) is a failed one saying why, with what was
  /// read until then.
  pub async fn container_log(
    &self,
    GetContainerLog {
      name,
      tail,
      timestamps,
    }: GetContainerLog,
  ) -> Log {
    let start_ts = komodo_timestamp();
    let (mut stdout, mut stderr) =
      (Capture::default(), Capture::default());
    let read = self
      .read_log(&name, tail, timestamps, |output| match output {
        LogOutput::StdErr { message } => stderr.push(&message),
        output => stdout.push(output.as_ref()),
      })
      .await;
    into_log("Get container log", start_ts, stdout, stderr, read)
  }

  /// The lines of both streams the terms are found in (or not, with
  /// `invert`), in the order they were written, as stdout.
  pub async fn search_container_log(
    &self,
    GetContainerLogSearch {
      name,
      terms,
      combinator,
      invert,
      timestamps,
    }: GetContainerLogSearch,
  ) -> Log {
    let start_ts = komodo_timestamp();
    let mut found = Capture::default();
    let read = async {
      let search = LogSearch::new(&terms, combinator, invert)?;
      let mut keep = |line: &[u8]| {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        if search.matches(line) {
          found.push(line);
          found.push(b"\n");
        }
      };
      // Of stdout and stderr: a long line comes in several parts,
      // which those of the other stream can come between.
      let mut lines = [Vec::new(), Vec::new()];
      self
        .read_log(&name, SEARCHED_LINES, timestamps, |output| {
          let is_stderr = matches!(output, LogOutput::StdErr { .. });
          let line = &mut lines[usize::from(is_stderr)];
          for part in
            output.as_ref().split_inclusive(|byte| *byte == b'\n')
          {
            line.extend_from_slice(part);
            if line.ends_with(b"\n") {
              keep(line);
              line.clear();
            }
          }
        })
        .await?;
      lines
        .iter()
        .filter(|line| !line.is_empty())
        .for_each(|line| keep(line));
      Ok(())
    }
    .await;
    into_log(
      "Search container log",
      start_ts,
      found,
      Capture::default(),
      read,
    )
  }

  async fn read_log(
    &self,
    name: &str,
    tail: u64,
    timestamps: bool,
    mut each: impl FnMut(LogOutput),
  ) -> anyhow::Result<()> {
    let options = LogsOptions {
      stdout: true,
      stderr: true,
      timestamps,
      tail: tail.to_string(),
      ..Default::default()
    };
    let name = url_path_name("container", name)?;
    let mut log = pin!(self.docker.logs(name, Some(options)));
    let read = async {
      while let Some(output) = log.try_next().await? {
        each(output);
      }
      anyhow::Ok(())
    };
    tokio::time::timeout(TIME_LIMIT, read).await.map_err(|_| {
      anyhow!(
        "Docker didn't send the whole log within {} seconds",
        TIME_LIMIT.as_secs()
      )
    })?
  }
}

fn into_log(
  stage: &str,
  start_ts: i64,
  stdout: Capture,
  stderr: Capture,
  read: anyhow::Result<()>,
) -> Log {
  let mut stderr = stderr.into_string();
  if let Err(e) = &read {
    if !stderr.is_empty() && !stderr.ends_with('\n') {
      stderr.push('\n');
    }
    stderr.push_str(&format!("{e:#}"));
  }
  Log {
    stage: stage.to_string(),
    command: String::new(),
    stdout: stdout.into_string(),
    stderr,
    success: read.is_ok(),
    start_ts,
    end_ts: komodo_timestamp(),
  }
}

/// Which lines of a log a search keeps.
struct LogSearch {
  terms: Vec<Regex>,
  combinator: SearchCombinator,
  invert: bool,
}

impl LogSearch {
  /// Each term is a regular expression. One which isn't valid is
  /// searched for as it is: `{"level":"error"` is what somebody
  /// looking through a log of JSON types.
  fn new(
    terms: &[String],
    combinator: SearchCombinator,
    invert: bool,
  ) -> anyhow::Result<LogSearch> {
    let terms = terms
      .iter()
      .map(|term| {
        Regex::new(term)
          .or_else(|_| Regex::new(&regex::escape(term)))
          .context("Can't search for this")
      })
      .collect::<anyhow::Result<_>>()?;
    Ok(LogSearch {
      terms,
      combinator,
      invert,
    })
  }

  fn matches(&self, line: &[u8]) -> bool {
    let mut found = self.terms.iter().map(|term| term.is_match(line));
    let matches = match self.combinator {
      SearchCombinator::And => found.all(|found| found),
      SearchCombinator::Or => {
        self.terms.is_empty() || found.any(|found| found)
      }
    };
    matches != self.invert
  }
}

#[cfg(test)]
mod tests {
  use axum::{Router, body::Body, http::Uri, response::Response};
  use serde_json::json;

  use super::*;

  /// A Docker with one container, `web`, which sends `log` in chunks
  /// of a few bytes, and what it was asked for.
  async fn docker_with_log(
    tty: bool,
    log: Vec<u8>,
  ) -> (DockerClient, tokio::sync::mpsc::UnboundedReceiver<String>)
  {
    let (asked, requests) = tokio::sync::mpsc::unbounded_channel();
    let app = Router::new().fallback(move |uri: Uri| {
      let answer = match uri.path().rsplit_once("/containers/") {
        Some((_, "web/json")) => Response::new(Body::from(
          json!({ "Config": { "Tty": tty } }).to_string(),
        )),
        Some((_, "web/logs")) => {
          asked.send(uri.query().unwrap().to_string()).unwrap();
          let chunks = log
            .chunks(5)
            .map(|chunk| std::io::Result::Ok(chunk.to_vec()))
            .collect::<Vec<_>>();
          Response::new(Body::from_stream(
            futures_util::stream::iter(chunks),
          ))
        }
        _ => Response::builder()
          .status(404)
          .body(Body::from(
            json!({ "message": "No such container" }).to_string(),
          ))
          .unwrap(),
      };
      async move { answer }
    });
    let listener =
      tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("tcp://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let docker = bollard::Docker::connect_with_http(
      &host,
      5,
      bollard::API_DEFAULT_VERSION,
    )
    .unwrap();
    (DockerClient { docker }, requests)
  }

  /// A part of a log as Docker frames it: 1 is stdout, 2 stderr.
  fn frame(stream: u8, text: &str) -> Vec<u8> {
    let mut frame = vec![stream, 0, 0, 0];
    frame.extend((text.len() as u32).to_be_bytes());
    frame.extend(text.as_bytes());
    frame
  }

  fn get(name: &str, tail: u64, timestamps: bool) -> GetContainerLog {
    GetContainerLog {
      name: name.to_string(),
      tail,
      timestamps,
    }
  }

  fn search(terms: &[&str]) -> GetContainerLogSearch {
    GetContainerLogSearch {
      name: String::from("web"),
      terms: terms.iter().map(|term| term.to_string()).collect(),
      combinator: SearchCombinator::And,
      invert: false,
      timestamps: false,
    }
  }

  #[tokio::test]
  async fn a_log_keeps_its_streams_apart() {
    let log =
      [frame(1, "one\n"), frame(2, "two\n"), frame(1, "three\n")]
        .concat();
    let (docker, mut requests) = docker_with_log(false, log).await;
    let log = docker.container_log(get("web", 100, true)).await;
    assert!(log.success, "{}", log.stderr);
    assert_eq!(log.stdout, "one\nthree\n");
    assert_eq!(log.stderr, "two\n");
    let asked = requests.recv().await.unwrap();
    for param in
      ["stdout=true", "stderr=true", "timestamps=true", "tail=100"]
    {
      assert!(asked.contains(param), "{asked}");
    }
    assert!(!asked.contains("follow=true"), "{asked}");
  }

  /// A container with a terminal of its own has one stream, unframed.
  #[tokio::test]
  async fn the_log_of_a_tty_container_is_read_as_it_is() {
    let (docker, _requests) =
      docker_with_log(true, b"one\r\ntwo".to_vec()).await;
    let log = docker.container_log(get("web", 100, false)).await;
    assert!(log.success, "{}", log.stderr);
    assert_eq!(log.stdout, "one\r\ntwo");
  }

  #[tokio::test]
  async fn a_log_which_cannot_be_read_says_why() {
    let (docker, _requests) =
      docker_with_log(false, Vec::new()).await;
    let log = docker.container_log(get("gone", 100, false)).await;
    assert!(!log.success);
    assert!(log.stderr.contains("No such container"), "{log:?}");
    let log = docker.container_log(get("../info", 100, false)).await;
    assert!(!log.success);
    assert!(log.stderr.contains("Invalid container name"), "{log:?}");
  }

  /// The lines come out in the order they were written, whichever
  /// stream they are of, a line in several parts as one.
  #[tokio::test]
  async fn a_search_finds_whole_lines_of_both_streams() {
    let log = [
      frame(1, "GET /a ok\n"),
      frame(2, "GET /b fai"),
      frame(1, "GET /c ok\nGET /d failed\n"),
      frame(2, "led\n"),
      frame(1, "GET /e failed"),
    ]
    .concat();
    let (docker, mut requests) = docker_with_log(false, log).await;
    let log = docker.search_container_log(search(&["failed"])).await;
    assert!(log.success, "{}", log.stderr);
    assert_eq!(
      log.stdout,
      "GET /d failed\nGET /b failed\nGET /e failed\n"
    );
    assert_eq!(log.stderr, "");
    assert!(requests.recv().await.unwrap().contains("tail=5000"));
    let log = docker.search_container_log(search(&["nothing"])).await;
    assert!(log.success && log.stdout.is_empty(), "{log:?}");
  }

  #[test]
  fn terms_are_combined_and_inverted() {
    use SearchCombinator::{And, Or};
    let found = |terms: &[&str], combinator, invert, line: &str| {
      let terms =
        terms.iter().map(|t| t.to_string()).collect::<Vec<_>>();
      LogSearch::new(&terms, combinator, invert)
        .unwrap()
        .matches(line.as_bytes())
    };
    for (terms, line, and, or) in [
      (["a", "b"].as_slice(), "b then a", true, true),
      (&["a", "b"], "a only", false, true),
      (&["a", "b"], "none", false, false),
      (&[], "anything", true, true),
      // Regular expressions, which mind the case.
      (&["^time.*(ms|s)$"], "time 12ms", true, true),
      (&["ERROR"], "error", false, false),
      // As Core sends a first term which begins with a dash.
      (&["[-]v"], "ran with -v", true, true),
      // Not valid ones are plain text.
      (
        &["{\"level\":\"error\""],
        "{\"level\":\"error\"}",
        true,
        true,
      ),
      (&["main("], "in main(", true, true),
    ] {
      for (combinator, expected) in [(And, and), (Or, or)] {
        assert_eq!(
          found(terms, combinator, false, line),
          expected,
          "{terms:?} {combinator} {line}"
        );
        assert_eq!(
          found(terms, combinator, true, line),
          !expected,
          "not {terms:?} {combinator} {line}"
        );
      }
    }
    // Bytes which are no text don't hide a line.
    let search =
      LogSearch::new(&[String::from("ok")], And, false).unwrap();
    assert!(search.matches(b"\xff\xfe ok"));
  }
}
