//! The log of a container, read through the Docker API.
//!
//! Terms and logs can be such that a search takes minutes. So it runs
//! on a thread of its own, where it holds up nothing else, one at a
//! time, and stops when its time is up.

use std::{
  sync::{Arc, LazyLock},
  time::Duration,
};

use anyhow::{Context, anyhow};
use bollard::{container::LogOutput, query_parameters::LogsOptions};
use futures_util::{Stream, TryStreamExt as _};
use periphery_client::api::container::{
  GetContainerLog, GetContainerLogSearch, check_search_terms,
};
use regex::bytes::{Regex, RegexBuilder};
use tegu_client::entities::{
  SearchCombinator, tegu_timestamp, update::Log,
};
use tokio::{
  sync::{Semaphore, mpsc},
  time::{Instant, timeout_at},
};

use super::{DockerClient, capture::Capture, url_path_name};

/// How long a log can take to be read, and searched.
const TIME_LIMIT: Duration = Duration::from_secs(10);

/// How many of the last lines a search looks through.
const SEARCHED_LINES: u64 = 5000;

/// How much of a line is searched and shown. A progress bar, or
/// output which isn't text, can go on without ever ending its line.
const MAX_LINE_BYTES: usize = 32 * 1024;

/// What a line longer than that ends with.
const CUT_LINE: &[u8] =
  b" ... the rest of this long line was left out";

/// How large a compiled term can be. The time a line takes grows with
/// it, and the time limit is only looked at between two of them.
const MAX_TERM_BYTES: usize = 256 * 1024;

/// How much memory a term can use to be searched for faster.
const MAX_TERM_CACHE_BYTES: usize = 1024 * 1024;

/// How many parts of a log wait to be searched, before no more are
/// read.
const WAITING_PARTS: usize = 16;

/// A search can keep a CPU busy until its time is up, so there is one
/// at a time. It has its permit until its thread is done, also when
/// nobody waits for the result anymore.
static SEARCHES: LazyLock<Arc<Semaphore>> =
  LazyLock::new(|| Arc::new(Semaphore::new(1)));

impl DockerClient {
  /// The last lines a container wrote. A log which can't be read (eg.
  /// the container is gone) is a failed one saying why, with what was
  /// read until then.
  pub async fn container_log(&self, request: GetContainerLog) -> Log {
    self.container_log_within(request, TIME_LIMIT).await
  }

  /// The lines of both streams the terms are found in (or not, with
  /// `invert`), in the order they were written, as stdout. What there
  /// is to say about the search is in stderr: why it failed, with
  /// what was found until then, or which term was searched for as
  /// plain text.
  pub async fn search_container_log(
    &self,
    request: GetContainerLogSearch,
  ) -> Log {
    self
      .search_container_log_within(request, TIME_LIMIT, &SEARCHES)
      .await
  }

  async fn container_log_within(
    &self,
    GetContainerLog {
      name,
      tail,
      timestamps,
    }: GetContainerLog,
    limit: Duration,
  ) -> Log {
    let start_ts = tegu_timestamp();
    let (mut stdout, mut stderr) =
      (Capture::default(), Capture::default());
    let read = async {
      let mut log = self.log_parts(&name, tail, timestamps)?;
      while let Some(part) = log.try_next().await? {
        match part {
          LogOutput::StdErr { message } => stderr.push(&message),
          part => stdout.push(part.as_ref()),
        }
        // However fast Docker sends, others get their turn.
        tokio::task::coop::consume_budget().await;
      }
      Ok(())
    };
    let read = timeout_at(Instant::now() + limit, read)
      .await
      .unwrap_or_else(|_| Err(not_sent_within(limit)));
    into_log(
      "Get container log",
      start_ts,
      stdout,
      stderr.into_string(),
      read,
    )
  }

  async fn search_container_log_within(
    &self,
    request: GetContainerLogSearch,
    limit: Duration,
    searches: &Arc<Semaphore>,
  ) -> Log {
    let start_ts = tegu_timestamp();
    let (Searched { found, notes }, searched) =
      match self.search(request, limit, searches).await {
        Ok(searched) => searched,
        Err(e) => (Searched::default(), Err(e)),
      };
    into_log("Search container log", start_ts, found, notes, searched)
  }

  /// What was found, and whether the whole log was searched.
  async fn search(
    &self,
    GetContainerLogSearch {
      name,
      terms,
      typed_terms,
      combinator,
      invert,
      timestamps,
    }: GetContainerLogSearch,
    limit: Duration,
    searches: &Arc<Semaphore>,
  ) -> anyhow::Result<(Searched, anyhow::Result<()>)> {
    let deadline = Instant::now() + limit;
    let terms = typed_terms.unwrap_or(terms);
    check_search_terms(&terms)?;
    let permit =
      timeout_at(deadline, searches.clone().acquire_owned())
        .await
        .map_err(|_| {
          anyhow!(
            "Another log is being searched on this server. Try again in a moment"
          )
        })??;
    let (parts, waiting) = mpsc::channel(WAITING_PARTS);
    let search = tokio::task::spawn_blocking(move || {
      let _permit = permit;
      let mut searched = Searched::default();
      let result = LogSearch::new(
        &terms,
        combinator,
        invert,
        &mut searched.notes,
      )
      .and_then(|search| {
        search.run(waiting, deadline.into_std(), &mut searched)
      });
      (searched, result)
    });
    let read = async {
      let mut log =
        self.log_parts(&name, SEARCHED_LINES, timestamps)?;
      while let Some(part) = log.try_next().await? {
        if parts.send(part).await.is_err() {
          // The search ended before the log. It says why.
          break;
        }
      }
      Ok(())
    };
    let read = timeout_at(deadline, read)
      .await
      .unwrap_or_else(|_| Err(not_sent_within(limit)));
    // Nothing more comes: the search ends with what it has.
    drop(parts);
    let (searched, result) =
      search.await.context("The search failed")?;
    let result = match result {
      Err(e) if e.is::<TimeIsUp>() => Err(anyhow!(
        "The search was stopped after {} seconds, before the end of the log",
        limit.as_secs_f32()
      )),
      result => result.and(read),
    };
    Ok((searched, result))
  }

  /// The parts of a log, as Docker sends them.
  fn log_parts(
    &self,
    name: &str,
    tail: u64,
    timestamps: bool,
  ) -> anyhow::Result<
    impl Stream<Item = Result<LogOutput, bollard::errors::Error>> + Unpin,
  > {
    let options = LogsOptions {
      stdout: true,
      stderr: true,
      timestamps,
      tail: tail.to_string(),
      ..Default::default()
    };
    let name = url_path_name("container", name)?;
    Ok(Box::pin(self.docker.logs(name, Some(options))))
  }
}

fn not_sent_within(limit: Duration) -> anyhow::Error {
  anyhow!(
    "Docker didn't send the whole log within {} seconds",
    limit.as_secs_f32()
  )
}

fn into_log(
  stage: &str,
  start_ts: i64,
  stdout: Capture,
  mut stderr: String,
  read: anyhow::Result<()>,
) -> Log {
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
    end_ts: tegu_timestamp(),
  }
}

#[derive(Default)]
struct Searched {
  found: Capture,
  /// What the user should know about the search.
  notes: String,
}

/// The time of a search ran out before the end of the log.
#[derive(Debug)]
struct TimeIsUp;

impl std::fmt::Display for TimeIsUp {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("The time is up")
  }
}

impl std::error::Error for TimeIsUp {}

/// The line a stream is at, without its end. Of one which is too
/// long, the start.
#[derive(Default)]
struct Line {
  bytes: Vec<u8>,
  cut: bool,
}

impl Line {
  fn push(&mut self, part: &[u8]) {
    let room = MAX_LINE_BYTES - self.bytes.len();
    self.cut |= part.len() > room;
    self.bytes.extend_from_slice(&part[..part.len().min(room)]);
  }

  fn clear(&mut self) {
    self.bytes.clear();
    self.cut = false;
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
  /// searched for as it is, which the `notes` then say:
  /// `{"level":"error"` is what somebody looking through a log of JSON
  /// types. One which is valid but too large is an error: as plain
  /// text, it would only seem not to be in the log.
  fn new(
    terms: &[String],
    combinator: SearchCombinator,
    invert: bool,
    notes: &mut String,
  ) -> anyhow::Result<LogSearch> {
    let compile = |term: &str| {
      RegexBuilder::new(term)
        .size_limit(MAX_TERM_BYTES)
        .dfa_size_limit(MAX_TERM_CACHE_BYTES)
        .build()
    };
    let terms = terms
      .iter()
      .map(|term| match compile(term) {
        Err(regex::Error::Syntax(e)) => {
          // The last line says what is wrong, those before show where.
          let why = e.lines().last().unwrap_or_default();
          let why = why.strip_prefix("error: ").unwrap_or(why);
          notes.push_str(&format!(
            "'{term}' was searched for as plain text, it is not a valid regular expression: {why}\n"
          ));
          compile(&regex::escape(term))
        }
        compiled => compiled,
      }
      .map_err(|e| match e {
        regex::Error::CompiledTooBig(_) => anyhow!(
          "The search term '{term}' is too complex. Use a simpler one, eg. with fewer or smaller repetitions, or [a-z0-9_] instead of \\w"
        ),
        e => anyhow!(e).context(format!("Can't search for '{term}'")),
      }))
      .collect::<anyhow::Result<_>>()?;
    Ok(LogSearch {
      terms,
      combinator,
      invert,
    })
  }

  /// Puts the matching lines of the `parts` into `found`, until there
  /// are no more parts or the time is up. The `notes` say when a line
  /// could have matched in the part which isn't searched.
  fn run(
    &self,
    mut parts: mpsc::Receiver<LogOutput>,
    deadline: std::time::Instant,
    Searched { found, notes }: &mut Searched,
  ) -> anyhow::Result<()> {
    let mut missed = 0;
    let mut keep = |line: &Line| {
      if self.matches(&line.bytes, deadline)? {
        found.push(&line.bytes);
        if line.cut {
          found.push(CUT_LINE);
        }
        found.push(b"\n");
      } else if line.cut && !self.invert {
        missed += 1;
      }
      anyhow::Ok(())
    };
    // Of stdout and stderr: a long line comes in several parts, which
    // those of the other stream can come between.
    let mut lines = [Line::default(), Line::default()];
    while let Some(output) = parts.blocking_recv() {
      let is_stderr = matches!(output, LogOutput::StdErr { .. });
      let line = &mut lines[usize::from(is_stderr)];
      for part in
        output.as_ref().split_inclusive(|byte| *byte == b'\n')
      {
        let ended = part.strip_suffix(b"\n");
        line.push(ended.unwrap_or(part));
        if ended.is_some() {
          keep(line)?;
          line.clear();
        }
      }
    }
    lines
      .iter()
      .filter(|line| !line.bytes.is_empty())
      .try_for_each(keep)?;
    if missed > 0 {
      notes.push_str(&format!(
        "Only the first {} KiB of a line are searched. Lines which are longer, and don't match up to there: {missed}\n",
        MAX_LINE_BYTES / 1024,
      ));
    }
    Ok(())
  }

  fn matches(
    &self,
    line: &[u8],
    deadline: std::time::Instant,
  ) -> Result<bool, TimeIsUp> {
    // Of `And` the first term which isn't found decides, of `Or` the
    // first which is.
    let decides = matches!(self.combinator, SearchCombinator::Or);
    let mut matches = !decides || self.terms.is_empty();
    for term in &self.terms {
      if std::time::Instant::now() >= deadline {
        return Err(TimeIsUp);
      }
      if term.is_match(line) == decides {
        matches = decides;
        break;
      }
    }
    Ok(matches != self.invert)
  }
}

#[cfg(test)]
mod tests {
  use axum::{Router, body::Body, http::Uri, response::Response};
  use serde_json::json;

  use super::*;

  /// What a Docker does after it sent the log.
  #[derive(Clone, Copy)]
  enum Then {
    End,
    Break,
    Hang,
  }

  /// A Docker with one container, `web`, which sends `log` in chunks
  /// of a few bytes, and what it was asked for.
  async fn docker_with_log(
    tty: bool,
    log: Vec<u8>,
  ) -> (DockerClient, mpsc::UnboundedReceiver<String>) {
    docker_with_log_then(tty, log, 5, Then::End).await
  }

  async fn docker_with_log_then(
    tty: bool,
    log: Vec<u8>,
    chunk: usize,
    then: Then,
  ) -> (DockerClient, mpsc::UnboundedReceiver<String>) {
    use futures_util::StreamExt as _;
    let (asked, requests) = mpsc::unbounded_channel();
    let app = Router::new().fallback(move |uri: Uri| {
      let answer = match uri.path().rsplit_once("/containers/") {
        Some((_, "web/json")) => Response::new(Body::from(
          json!({ "Config": { "Tty": tty } }).to_string(),
        )),
        Some((_, "web/logs")) => {
          asked.send(uri.query().unwrap().to_string()).unwrap();
          let chunks = log
            .chunks(chunk)
            .map(|chunk| std::io::Result::Ok(chunk.to_vec()))
            .collect::<Vec<_>>();
          let end = futures_util::stream::once(async move {
            match then {
              Then::End => Ok(Vec::new()),
              Then::Break => {
                // Not before the log is on its way.
                tokio::time::sleep(Duration::from_millis(200)).await;
                Err(std::io::Error::other("broken"))
              }
              Then::Hang => std::future::pending().await,
            }
          });
          Response::new(Body::from_stream(
            futures_util::stream::iter(chunks).chain(end),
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
      typed_terms: None,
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
      LogSearch::new(&terms, combinator, invert, &mut String::new())
        .unwrap()
        .matches(line.as_bytes(), in_a_minute())
        .unwrap()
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
    let search = LogSearch::new(
      &[String::from("ok")],
      And,
      false,
      &mut String::new(),
    )
    .unwrap();
    assert!(search.matches(b"\xff\xfe ok", in_a_minute()).unwrap());
  }

  fn in_a_minute() -> std::time::Instant {
    std::time::Instant::now() + Duration::from_secs(60)
  }

  /// Searches as [DockerClient::search_container_log] does, with a
  /// shorter limit and not waiting for the other tests.
  async fn search_within(
    docker: &DockerClient,
    request: GetContainerLogSearch,
    limit: Duration,
  ) -> Log {
    let searches = Arc::new(Semaphore::new(1));
    docker
      .search_container_log_within(request, limit, &searches)
      .await
  }

  /// A term just small enough, and slow: many times slower still when
  /// the tests are built without optimizing the regex crate, as in CI.
  const SLOW_TERM: &str = r"(?s-u)[a-z ].{0,1500}[\x80-\xff]";

  /// The log for it, which takes many seconds. Its lines are short, as
  /// a search only ends between two of them.
  fn slow_log() -> Vec<u8> {
    let line = "a lot of words which match until the end ".repeat(40);
    frame(1, &format!("{line}\n")).repeat(1750)
  }

  /// On a runtime with one thread, where matching would hold up all
  /// there is.
  #[tokio::test]
  async fn a_slow_search_ends_in_time_and_holds_up_nothing() {
    const LIMIT: Duration = Duration::from_secs(1);
    let (docker, _requests) =
      docker_with_log_then(false, slow_log(), 64 * 1024, Then::End)
        .await;
    let start = Instant::now();
    let searching = tokio::spawn(async move {
      search_within(&docker, search(&[SLOW_TERM]), LIMIT).await
    });
    let (mut last, mut longest) = (Instant::now(), Duration::ZERO);
    while !searching.is_finished() {
      tokio::time::sleep(Duration::from_millis(5)).await;
      longest = longest.max(last.elapsed());
      last = Instant::now();
    }
    let took = start.elapsed();
    let log = searching.await.unwrap();
    assert!(!log.success);
    assert_eq!(
      log.stderr,
      "The search was stopped after 1 seconds, before the end of the log"
    );
    // The line it was at when the time was up is searched to its end.
    assert!(took >= LIMIT && took < 4 * LIMIT, "{took:?}");
    assert!(longest < LIMIT / 2, "{longest:?}");
  }

  /// Not even one nobody waits for anymore leaves room for a second
  /// thread, and one which waits has an end, too.
  #[tokio::test]
  async fn there_is_one_search_at_a_time() {
    let (docker, mut requests) =
      docker_with_log_then(false, slow_log(), 64 * 1024, Then::End)
        .await;
    let searches = Arc::new(Semaphore::new(1));
    let first = tokio::spawn({
      let (docker, searches) = (docker.clone(), searches.clone());
      async move {
        docker
          .search_container_log_within(
            search(&[SLOW_TERM]),
            Duration::from_secs(1),
            &searches,
          )
          .await
      }
    });
    requests.recv().await.unwrap();
    // Until the thread is at a line.
    tokio::time::sleep(Duration::from_millis(200)).await;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let log = docker
      .search_container_log_within(
        search(&["words"]),
        Duration::from_millis(10),
        &searches,
      )
      .await;
    assert!(!log.success);
    assert!(log.stderr.contains("Another log is being"), "{log:?}");
    // The thread ends by itself.
    let ended = tokio::time::timeout(
      Duration::from_secs(5),
      searches.acquire(),
    );
    drop(ended.await.unwrap().unwrap());
  }

  /// What Docker sent until it stopped is there, with the reason why
  /// it isn't all.
  #[tokio::test]
  async fn a_log_which_ends_halfway_keeps_what_was_read() {
    let log = [frame(1, "one ok\n"), frame(2, "two ok\n")].concat();
    let limit = Duration::from_millis(500);
    for (then, reason) in [
      (Then::Break, "error reading a body"),
      (Then::Hang, "Docker didn't send the whole log within 0.5"),
    ] {
      let (docker, _requests) =
        docker_with_log_then(false, log.clone(), 5, then).await;
      let start = Instant::now();
      let read = docker
        .container_log_within(get("web", 100, false), limit)
        .await;
      let found =
        search_within(&docker, search(&["ok"]), limit).await;
      assert!(start.elapsed() < 4 * limit, "{:?}", start.elapsed());
      assert!(!read.success && !found.success);
      assert_eq!(read.stdout, "one ok\n");
      assert!(read.stderr.starts_with("two ok\n"), "{read:?}");
      assert!(read.stderr.contains(reason), "{read:?}");
      assert_eq!(found.stdout, "one ok\ntwo ok\n");
      assert!(found.stderr.contains(reason), "{found:?}");
    }
  }

  /// Of a line without an end only the start is held, searched and
  /// shown.
  #[tokio::test]
  async fn a_long_line_is_cut() {
    let part = "10% \r".repeat(3000);
    let long = "x".repeat(MAX_LINE_BYTES);
    let log = [
      frame(1, "start "),
      frame(1, &part).repeat(10),
      frame(2, "between start\n"),
      frame(1, " too late\nnext start\n"),
      // Exactly as long as a line can be.
      frame(1, &format!("{long}\n")),
      frame(1, &format!("{long}xstart\n")),
    ]
    .concat();
    let (docker, _requests) =
      docker_with_log_then(false, log, 4096, Then::End).await;
    let limit = Duration::from_secs(5);
    let search_for = async |term| {
      let log = search_within(&docker, search(&[term]), limit).await;
      assert!(log.success, "{}", log.stderr);
      (log.stdout, log.stderr)
    };
    let found = async |term| search_for(term).await.0;
    let cut = String::from_utf8_lossy(CUT_LINE);
    let start = format!("start {}", part.repeat(10));
    let start = &start[..MAX_LINE_BYTES];
    assert_eq!(
      found("start").await,
      format!("between start\n{start}{cut}\nnext start\n")
    );
    let (stdout, stderr) = search_for("late").await;
    assert_eq!(stdout, "");
    // The one it is in, and the one of only x.
    assert!(stderr.ends_with("up to there: 2\n"), "{stderr}");
    assert_eq!(search_for("10|xx").await.1, "");
    // What the start of a line has isn't changed by its rest.
    let mut without = search(&["10|xx"]);
    without.invert = true;
    let log = search_within(&docker, without, limit).await;
    assert_eq!(log.stdout, "between start\nnext start\n");
    assert_eq!(log.stderr, "");
    assert_eq!(found("^x+$").await, format!("{long}\n{long}{cut}\n"));

    let mut line = Line::default();
    (0..100).for_each(|_| line.push(part.as_bytes()));
    assert_eq!(line.bytes.len(), MAX_LINE_BYTES);
  }

  #[tokio::test]
  async fn a_search_says_what_became_of_its_terms() {
    let log = frame(1, "in main(\nerror: ignored\nran with -main(\n");
    let (docker, _requests) = docker_with_log(false, log).await;
    let limit = Duration::from_secs(5);
    let found = async |request| {
      let log = search_within(&docker, request, limit).await;
      (log.success, log.stdout, log.stderr)
    };

    // Not valid: as plain text, and it says so.
    let (success, stdout, stderr) = found(search(&["main("])).await;
    assert!(success);
    assert_eq!(stdout, "in main(\nran with -main(\n");
    assert_eq!(
      stderr,
      "'main(' was searched for as plain text, it is not a valid regular expression: unclosed group\n"
    );
    let (success, stdout, stderr) =
      found(search(&["error(?!.*ignored)"])).await;
    assert!(success && stdout.is_empty(), "{stdout}");
    assert!(
      stderr.contains("as plain text")
        && stderr.contains("look-ahead"),
      "{stderr}"
    );

    // Valid, but too large: not searched for at all.
    for term in [
      r"[a-z ](?:.{0,100}[a-z ]){20}[\x{400}-\x{4ff}]",
      r"(?s-u)[a-z ].{0,20000}[\x80-\xff]",
    ] {
      let (success, stdout, stderr) = found(search(&[term])).await;
      assert!(!success && stdout.is_empty(), "{stdout}");
      assert!(stderr.contains("is too complex"), "{stderr}");
      assert!(stderr.contains(r"instead of \w"), "{stderr}");
    }

    // Core changes a leading dash for an older agent. This one has
    // the term as it was typed, else it takes what there is.
    let mut dash = search(&["[-]main("]);
    dash.typed_terms = Some(vec![String::from("-main(")]);
    let (success, stdout, stderr) = found(dash).await;
    assert!(success);
    assert_eq!(stdout, "ran with -main(\n");
    assert!(stderr.starts_with("'-main(' was"), "{stderr}");
    let (_, stdout, _) = found(search(&["[-]main"])).await;
    assert_eq!(stdout, "ran with -main(\n");
  }

  #[tokio::test]
  async fn a_search_has_a_limit_of_terms() {
    let (docker, mut requests) =
      docker_with_log(false, frame(1, "aé\n")).await;
    let limit = Duration::from_secs(5);
    let long = "é".repeat(500);
    let longer = "é".repeat(501);
    for terms in [["é"; 10].as_slice(), &[&long]] {
      let log = search_within(&docker, search(terms), limit).await;
      assert!(log.success, "{}", log.stderr);
      requests.recv().await.unwrap();
    }
    for (terms, reason) in [
      (["é"; 11].as_slice(), "at most 10 terms at once, not 11"),
      (&["é", &longer], "at most 500 characters, not 501"),
    ] {
      let log = search_within(&docker, search(terms), limit).await;
      assert!(!log.success);
      assert!(log.stderr.contains(reason), "{}", log.stderr);
    }
    // Docker wasn't asked.
    assert!(requests.try_recv().is_err());
  }
}
