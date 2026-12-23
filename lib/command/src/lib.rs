use std::{
  path::PathBuf, process::Stdio, sync::OnceLock, time::Duration,
};

use komodo_client::entities::{komodo_timestamp, update::Log};
use tokio::{
  io::{AsyncRead, AsyncReadExt as _},
  process::Command,
};
use tokio_util::sync::CancellationToken;

mod options;
mod output;

pub use options::*;
pub use output::*;

/// Commands are run directly, and cannot include '&&'
pub async fn run_komodo_standard_command(
  stage: &str,
  command: impl Into<String>,
  options: CommandOptions,
) -> Log {
  let command = command.into();
  let start_ts = komodo_timestamp();
  let output = run_standard_command(&command, options).await;
  output_into_log(stage, command, start_ts, output)
}

/// Commands are wrapped in 'sh -c', and can include '&&'
pub async fn run_komodo_shell_command(
  stage: &str,
  command: impl Into<String>,
  options: CommandOptions,
) -> Log {
  let command = command.into();
  let start_ts = komodo_timestamp();
  let output = run_shell_command(&command, options).await;
  output_into_log(stage, command, start_ts, output)
}

/// Replaces each secret value in `text` with its `<NAME>`
/// placeholder, like [svi::replace_in_string], but longest value
/// first. The replacers come out of sets, in any order, and a secret
/// replaced before a longer one containing it (`admin` before
/// `admin:<password hash>`) leaves the rest of the longer one in
/// plaintext.
pub fn replace_secrets<'a>(
  text: &str,
  replacers: impl IntoIterator<Item = &'a (String, String)>,
) -> String {
  svi::replace_in_string(text, longest_first(replacers))
}

/// The replacers to apply in order, longest value first. Empty
/// values are left out: they would put the placeholder between
/// every char.
fn longest_first<'a>(
  replacers: impl IntoIterator<Item = &'a (String, String)>,
) -> Vec<&'a (String, String)> {
  let mut replacers = replacers
    .into_iter()
    .filter(|(value, _)| !value.is_empty())
    .collect::<Vec<_>>();
  // Equal lengths are ordered too, so the result
  // never depends on the order they came in.
  replacers
    .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
  replacers
}

pub fn output_into_log(
  stage: &str,
  command: String,
  start_ts: i64,
  output: CommandOutput,
) -> Log {
  let success = output.success();
  Log {
    stage: stage.to_string(),
    stdout: output.stdout,
    stderr: output.stderr,
    command,
    success,
    start_ts,
    end_ts: komodo_timestamp(),
  }
}

/// Commands are run directly, and cannot include '&&'.
///
/// See [CommandOptions] for the `timeout`.
pub async fn run_standard_command(
  command: &str,
  options: CommandOptions,
) -> CommandOutput {
  let lexed = if let Some(lexed) = shlex::split(command)
    && !lexed.is_empty()
  {
    lexed
  } else {
    return CommandOutput::from_err(std::io::Error::other(
      "Command lexed into empty args",
    ));
  };

  let mut cmd = Command::new(&lexed[0]);

  cmd.args(&lexed[1..]).kill_on_drop(true);

  run_command(cmd, options).await
}

fn shell() -> &'static str {
  static DEFAULT_SHELL: OnceLock<String> = OnceLock::new();
  DEFAULT_SHELL.get_or_init(|| {
    if PathBuf::from("/bin/bash").exists() {
      String::from("/bin/bash")
    } else if PathBuf::from("/usr/bin/bash").exists() {
      String::from("/usr/bin/bash")
    } else if PathBuf::from("/bin/sh").exists() {
      String::from("/bin/sh")
    } else if PathBuf::from("/usr/bin/sh").exists() {
      String::from("/usr/bin/sh")
    } else {
      // try to use sh wherever it is on host by name.
      String::from("sh")
    }
  })
}

/// Commands are wrapped in 'sh -c', and can include '&&'.
///
/// See [CommandOptions] for the `timeout`.
pub async fn run_shell_command(
  command: &str,
  options: CommandOptions,
) -> CommandOutput {
  let mut cmd = Command::new(shell());

  cmd.args(["-c", command]).kill_on_drop(true);

  run_command(cmd, options).await
}

/// Runs the command to completion, returning its output, each stream
/// capped to its start and end (see [Capture]).
///
/// With a `timeout`, the child is spawned in its own process group
/// (via `process_group(0)`, so the child's pid is also its process
/// group id). If the timeout elapses before the command finishes, the
/// entire process group is killed with `SIGKILL`, not just the direct
/// child, so any descendants the command spawned (e.g. processes
/// started by a `sh -c` wrapper) are torn down too.
/// `kill_on_drop(true)` remains set as a backstop to reap the direct child.
/// A killed command fails with what it printed until then, the reason
/// appended to its stderr.
async fn run_command(
  mut cmd: Command,
  CommandOptions { timeout }: CommandOptions,
) -> CommandOutput {
  // The output is read as the command runs, into a bounded [Capture].
  cmd
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

  // Place the child in a new process group so the whole group can be
  // signalled together. Only needed when there is something to signal on.
  if timeout.is_some() {
    cmd.process_group(0);
  }

  let mut child = match cmd.spawn() {
    Ok(child) => child,
    Err(e) => return CommandOutput::from_err(e),
  };

  // Because of `process_group(0)`, the child's pid equals its pgid.
  let pid = child.id();

  // Read both while waiting: a full pipe would block the child. The
  // reads live out here, not in the future raced against the timeout
  // below, so a killed command still returns what it printed until
  // then.
  let stop_reading = CancellationToken::new();
  let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
  let mut reads = std::pin::pin!(async {
    tokio::join!(
      capture(stdout, &stop_reading),
      capture(stderr, &stop_reading)
    )
  });
  let mut wait = std::pin::pin!(child.wait());

  // Nothing to signal on, so just wait for it to finish.
  let Some(timeout) = timeout else {
    let (status, (stdout, stderr)) = tokio::join!(wait, reads);
    return match status {
      Ok(status) => CommandOutput::captured(status, stdout, stderr),
      Err(e) => CommandOutput::from_err(e),
    };
  };
  let mut on_timeout = std::pin::pin!(tokio::time::sleep(timeout));

  // Each of `wait` and `reads` is polled until it is done and never
  // after, so neither result is lost when the timeout fires in between.
  let mut status = None;
  let mut output = None;
  loop {
    tokio::select! {
      res = &mut wait, if status.is_none() => status = Some(res),
      res = &mut reads, if output.is_none() => output = Some(res),
      _ = &mut on_timeout => break,
    }
    match (status.take(), output.take()) {
      (Some(Ok(status)), Some((stdout, stderr))) => {
        return CommandOutput::captured(status, stdout, stderr);
      }
      (Some(Err(e)), _) => return CommandOutput::from_err(e),
      // Not both done yet.
      (still_waiting, still_reading) => {
        status = still_waiting;
        output = still_reading;
      }
    }
  }

  kill_process_group(pid);

  // The pipes close once the killed group is gone. A process which
  // left the group (eg. through `setsid`) may hold them open: read
  // for a moment more at most, then keep what was read.
  let (stdout, stderr) = match output {
    Some(output) => output,
    None => {
      match tokio::time::timeout(KILLED_OUTPUT_GRACE, &mut reads)
        .await
      {
        Ok(output) => output,
        Err(_) => {
          stop_reading.cancel();
          reads.await
        }
      }
    }
  };
  CommandOutput::killed(
    stdout,
    stderr,
    &format!(
      "Command timed out after {:.1}s (process group killed)",
      timeout.as_secs_f64(),
    ),
  )
}

/// How long the output of a killed command is read on for, waiting
/// for its pipes to close.
const KILLED_OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// Reads the pipe to its end into a [Capture]. A read error, or
/// `stop`, ends the capture with what was read.
async fn capture(
  pipe: Option<impl AsyncRead + Unpin>,
  stop: &CancellationToken,
) -> Capture {
  let mut capture = Capture::default();
  let Some(mut pipe) = pipe else {
    return capture;
  };
  let mut buf = vec![0u8; 64 * 1024];
  loop {
    let read = tokio::select! {
      // First, so a pipe which always has more to read still stops.
      biased;
      _ = stop.cancelled() => return capture,
      read = pipe.read(&mut buf) => read,
    };
    match read {
      Ok(0) | Err(_) => return capture,
      Ok(n) => capture.push(&buf[..n]),
    }
  }
}

/// Kills the entire process group led by `pid`.
///
/// A negative pid targets the whole group, so a child spawned with
/// `process_group(0)` (group leader) is killed along with all of its
/// descendants.
fn kill_process_group(pid: Option<u32>) {
  let Some(pid) = pid else {
    return;
  };
  // SAFETY: `kill` is a simple syscall with no memory safety concerns;
  // we only signal our own child's process group.
  unsafe {
    libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
  }
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;

  fn replacers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
      .iter()
      .map(|(value, name)| (value.to_string(), name.to_string()))
      .collect()
  }

  /// A secret contained in another is replaced after it, whatever
  /// order the replacers come in, so none of the longer one stays.
  #[test]
  fn secrets_are_replaced_longest_first() {
    let user = ("admin", "BASIC_AUTH_USER");
    let auth = ("admin:$apr1$Qx..$hash", "BASIC_AUTH");
    let text = "user admin, auth admin:$apr1$Qx..$hash";
    let expected = "user <BASIC_AUTH_USER>, auth <BASIC_AUTH>";
    assert_eq!(
      replace_secrets(text, &replacers(&[user, auth])),
      expected
    );
    assert_eq!(
      replace_secrets(text, &replacers(&[auth, user])),
      expected
    );
    // The interpolator hands them over in a set.
    let set = replacers(&[user, auth])
      .into_iter()
      .collect::<std::collections::HashSet<_>>();
    assert_eq!(replace_secrets(text, &set), expected);
  }

  #[test]
  fn empty_secret_values_are_skipped() {
    assert_eq!(
      replace_secrets(
        "abc hunter2",
        &replacers(&[("", "EMPTY"), ("hunter2", "PASSWORD")])
      ),
      "abc <PASSWORD>"
    );
  }

  /// On timeout, a backgrounded grandchild (here `sleep 31337`, started
  /// with `&` so it is not the direct child of our spawned shell) must be
  /// killed along with the rest of the process group.
  #[tokio::test]
  async fn timeout_kills_process_group() {
    // Unique sleep duration so we can pgrep for exactly this process.
    let marker = "sleep 31337";
    let out = run_shell_command(
      &format!("{marker} & sleep 31336"),
      CommandOptions::default().timeout(Duration::from_millis(300)),
    )
    .await;

    // The command should have reported a timeout failure.
    assert!(!out.success(), "expected timeout failure, got: {out:?}");
    assert!(
      out.stderr.contains("timed out"),
      "expected timeout error, got: {out:?}"
    );

    // Give the kernel a moment to reap the killed group.
    tokio::time::sleep(Duration::from_millis(200)).await;

    let still_running = std::process::Command::new("pgrep")
      .args(["-f", marker])
      .output()
      .expect("pgrep should run");
    let pids = String::from_utf8_lossy(&still_running.stdout);
    let pids = pids.trim();
    assert!(
      pids.is_empty(),
      "backgrounded grandchild survived timeout: pids={pids:?}"
    );
  }

  /// Neither runner configures stdout/stderr itself, [run_command]
  /// does. Output must be captured with and without a timeout, rather
  /// than leaking to the parent.
  #[tokio::test]
  async fn output_is_captured_on_both_spawn_paths() {
    // No timeout.
    let fast =
      run_standard_command("echo out", CommandOptions::default())
        .await;
    assert!(fast.success(), "{fast:?}");
    assert_eq!(fast.stdout.trim(), "out");

    // With a timeout.
    let spawned = run_shell_command(
      "echo out; echo err >&2",
      CommandOptions::default().timeout(Duration::from_secs(10)),
    )
    .await;
    assert!(spawned.success(), "{spawned:?}");
    assert_eq!(spawned.stdout.trim(), "out");
    assert_eq!(spawned.stderr.trim(), "err");
  }

  /// A command printing more than a response can carry keeps the
  /// start and the end of each stream, saying how much was left out,
  /// with and without a timeout.
  #[tokio::test]
  async fn large_output_keeps_its_start_and_end() {
    // 5 MiB of 'a' between a start and an end marker, on both streams.
    let command = "echo START; head -c 5242880 /dev/zero | tr '\\0' a; echo; echo END; echo START >&2; head -c 5242880 /dev/zero | tr '\\0' b >&2; echo >&2; echo END >&2";
    for options in [
      CommandOptions::default(),
      CommandOptions::default().timeout(Duration::from_secs(60)),
    ] {
      let out = run_shell_command(command, options).await;
      assert!(out.success(), "{}", out.stderr.len());
      for stream in [&out.stdout, &out.stderr] {
        assert!(stream.starts_with("START\n"));
        assert!(stream.ends_with("\nEND\n"));
        let omitted = 6 + 5242880 + 1 + 4
          - CAPTURE_HEAD_BYTES
          - CAPTURE_TAIL_BYTES;
        assert!(
          stream.contains(&format!(
            "... {omitted} bytes of output omitted"
          )),
          "{}",
          &stream[CAPTURE_HEAD_BYTES..CAPTURE_HEAD_BYTES + 100]
        );
        assert!(
          stream.len()
            < CAPTURE_HEAD_BYTES + CAPTURE_TAIL_BYTES + 200
        );
      }
    }
  }

  #[test]
  fn captures_keep_start_and_end() {
    // Small: as is, across pushes.
    let mut capture = Capture::default();
    capture.push(b"hello ");
    capture.push(b"world");
    assert_eq!(capture.into_string(), "hello world");

    // Large, in pieces of every size.
    let total = CAPTURE_HEAD_BYTES + CAPTURE_TAIL_BYTES + 1000;
    let bytes = (0..total)
      .map(|i| b'a' + (i % 26) as u8)
      .collect::<Vec<_>>();
    for piece in [1, 7, 4096, CAPTURE_TAIL_BYTES + 5, total] {
      let mut capture = Capture::default();
      for chunk in bytes.chunks(piece) {
        capture.push(chunk);
      }
      let text = capture.into_string();
      let head =
        String::from_utf8_lossy(&bytes[..CAPTURE_HEAD_BYTES]);
      let tail =
        String::from_utf8_lossy(&bytes[total - CAPTURE_TAIL_BYTES..]);
      assert!(text.starts_with(head.as_ref()), "{piece}");
      assert!(text.ends_with(tail.as_ref()), "{piece}");
      assert!(
        text.contains("... 1000 bytes of output omitted"),
        "{piece}"
      );
    }
  }

  /// A command stopped by its timeout returns
  /// what it printed until then, the reason appended to stderr.
  #[tokio::test]
  async fn a_killed_command_keeps_its_output() {
    let command = "echo out-before; echo err-before >&2; sleep 30";
    let out = run_shell_command(
      command,
      CommandOptions::default().timeout(Duration::from_millis(500)),
    )
    .await;
    assert!(!out.success(), "{out:?}");
    assert_eq!(out.stdout, "out-before\n");
    assert_eq!(
      out.stderr,
      "err-before\nCommand timed out after 0.5s (process group killed)"
    );

    // Nothing printed: the reason alone.
    let out = run_shell_command(
      "sleep 30",
      CommandOptions::default().timeout(Duration::from_millis(100)),
    )
    .await;
    assert_eq!(out.stdout, "");
    assert_eq!(
      out.stderr,
      "Command timed out after 0.1s (process group killed)"
    );
  }

  /// The output of a killed command stays capped like any other.
  #[tokio::test]
  async fn a_killed_command_keeps_its_output_capped() {
    let out = run_shell_command(
      "echo START; head -c 5242880 /dev/zero | tr '\\0' a; echo; echo END; sleep 30",
      CommandOptions::default().timeout(Duration::from_secs(2)),
    )
    .await;
    assert!(!out.success());
    assert!(out.stdout.starts_with("START\n"));
    assert!(out.stdout.ends_with("\nEND\n"));
    assert!(out.stdout.contains("bytes of output omitted"));
    assert!(
      out.stdout.len()
        < CAPTURE_HEAD_BYTES + CAPTURE_TAIL_BYTES + 200
    );
    assert!(out.stderr.contains("timed out"), "{}", out.stderr);
  }

  /// A process which left the killed group (`setsid`) keeps the
  /// pipes open: the command still returns, shortly after the kill,
  /// with what was printed.
  #[tokio::test]
  async fn a_killed_command_returns_while_its_pipes_stay_open() {
    let start = std::time::Instant::now();
    let out = run_shell_command(
      "setsid sleep 4 & echo out-before; sleep 30",
      CommandOptions::default().timeout(Duration::from_millis(500)),
    )
    .await;
    let elapsed = start.elapsed();
    assert!(
      elapsed < Duration::from_millis(500) + KILLED_OUTPUT_GRACE * 2,
      "{elapsed:?}"
    );
    assert_eq!(out.stdout, "out-before\n");
    assert!(
      out.stderr.ends_with("(process group killed)"),
      "{out:?}"
    );
  }
}
