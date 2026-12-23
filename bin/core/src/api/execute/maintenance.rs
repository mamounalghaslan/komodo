use std::{fmt::Write as _, sync::OnceLock};

use anyhow::{Context, anyhow};
use database::{bson::Document, mungos::find::find_collect};
use formatting::{bold, format_serror};
use futures_util::{StreamExt, stream::FuturesOrdered};
use komodo_client::{
  api::execute::{
    BackupCoreDatabase, RotateAllServerKeys, RotateCoreKeys,
  },
  entities::{
    server::{Server, ServerState},
    update::Update,
  },
};
use mogh_resolver::Resolve;
use tokio::sync::Mutex;

use crate::{
  api::execute::ExecuteArgs,
  config::core_keys,
  helpers::{
    core_key_rotation::{
      CoreKeyRotation, CoreKeyRotationPlan, PeripherySteps,
      check_key_file_outside_docker_secrets, rotate_core_keys,
    },
    status::NotFound,
    update::update_update,
  },
  resource::{
    self, ServerKeyRotation, lock_key_rotation, rotate_server_keys,
  },
  state::{db_client, server_status_cache},
};

/// Makes sure the method can only be called once at a time
fn backup_database_lock() -> &'static Mutex<()> {
  static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
  LOCK.get_or_init(Default::default)
}

impl Resolve<ExecuteArgs> for BackupCoreDatabase {
  #[instrument(
    "BackupCoreDatabase",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> Result<Self::Response, Self::Error> {
    let _lock = backup_database_lock()
      .try_lock()
      .context("Backup already in progress...")?;

    let mut update = update.clone();

    update_update(update.clone()).await?;

    let res = crate::backup::run_nightly().await;

    update.logs.push(res);
    update.finalize();

    update_update(update.clone()).await?;

    Ok(update)
  }
}

//

impl Resolve<ExecuteArgs> for RotateAllServerKeys {
  #[instrument(
    "RotateAllServerKeys",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> Result<Self::Response, Self::Error> {
    let _lock = lock_key_rotation()?;

    let mut update = update.clone();

    update_update(update.clone()).await?;

    let mut servers = db_client()
      .servers
      .find(Document::new())
      .await
      .context("Failed to query servers from database")?;

    let server_status_cache = server_status_cache();

    let mut log = String::new();

    while let Some(server) = servers.next().await {
      let server = match server {
        Ok(server) => server,
        Err(e) => {
          warn!("Failed to parse Server | {e:#}");
          continue;
        }
      };
      // The query read this Server before the ones ahead of it were
      // rotated. It is read again now, so its rotation works from
      // the keys the Server has (the next key is stored only on
      // those), and from whether it is still rotated at all.
      let server = match resource::get::<Server>(&server.id).await {
        Ok(server) => server,
        Err(e) if e.downcast_ref::<NotFound>().is_some() => {
          let _ = write!(
            &mut log,
            "\nSkipping {}: Server Deleted ⚙️",
            bold(&server.name)
          );
          continue;
        }
        Err(e) => {
          record_server_key_rotation(
            &mut update,
            &mut log,
            &server.name,
            Err(e.context(
              "Failed to read the Server before rotating its keys",
            )),
          );
          continue;
        }
      };
      if !server.config.auto_rotate_keys {
        let _ = write!(
          &mut log,
          "\nSkipping {}: Key Rotation Disabled ⚙️",
          bold(&server.name)
        );
        continue;
      }
      let Some(status) = server_status_cache.get(&server.id).await
      else {
        let _ = write!(
          &mut log,
          "\nSkipping {}: No Status ⚠️",
          bold(&server.name)
        );
        continue;
      };
      match status.state {
        ServerState::Disabled => {
          let _ = write!(
            &mut log,
            "\nSkipping {}: Server Disabled ⚙️",
            bold(&server.name)
          );
          continue;
        }
        ServerState::NotOk => {
          let _ = write!(
            &mut log,
            "\nSkipping {}: Server Not Ok ⚠️",
            bold(&server.name)
          );
          continue;
        }
        _ => {}
      }
      let rotation = rotate_server_keys(&server).await;
      record_server_key_rotation(
        &mut update,
        &mut log,
        &server.name,
        rotation,
      );
    }

    update.push_simple_log("Rotate Server Keys", log);
    update.finalize();
    update_update(update.clone()).await?;

    Ok(update)
  }
}

/// Records how the rotation of the Server `name`'s keys went, in
/// RotateAllServerKeys: a line of `log`, or an error log of `update`
/// for a rotation which failed. A key which isn't rotated (given
/// inline, a key file Periphery can't rotate where it is, eg. a
/// read-only secret mount, a Periphery before v2.4, or a Server whose
/// disk is being scanned or cleaned up) is a skip with why, never a
/// failure: the daily rotation job asks again every day.
fn record_server_key_rotation(
  update: &mut Update,
  log: &mut String,
  name: &str,
  rotation: anyhow::Result<ServerKeyRotation>,
) {
  match rotation {
    Ok(ServerKeyRotation::Rotated(_)) => {
      let _ = write!(log, "\nRotated keys for {} ✅", bold(name));
    }
    Ok(ServerKeyRotation::NotRotatable) => {
      let _ = write!(
        log,
        "\nSkipping {}: Private Key Given Inline ⚙️",
        bold(name)
      );
    }
    Ok(ServerKeyRotation::KeyFileNotRotatable(reason)) => {
      let _ = write!(
        log,
        "\nSkipping {}: Key File Not Rotatable ⚙️ {reason}",
        bold(name)
      );
    }
    Ok(ServerKeyRotation::PeripheryBeforeV2_4(known)) => {
      let _ = write!(
        log,
        "\nSkipping {}: Periphery Before v2.4 ⚙️ It can't rotate its keys ({known}). Update Periphery to v2.4 or newer",
        bold(name)
      );
    }
    Ok(ServerKeyRotation::DiskWork(running)) => {
      let _ = write!(
        log,
        "\nSkipping {}: {running} is running on it ⚙️",
        bold(name)
      );
    }
    Err(e) => {
      update.push_error_log(
        "Key Rotation Failure",
        format_serror(
          &e.context(format!("Failed to rotate {} keys", bold(name)))
            .into(),
        ),
      );
    }
  }
}

impl Resolve<ExecuteArgs> for RotateCoreKeys {
  #[instrument(
    "RotateCoreKeys",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      force = self.force,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> Result<Self::Response, Self::Error> {
    let _lock = lock_key_rotation()?;

    let mut update = update.clone();

    update_update(update.clone()).await?;

    let core_keys = core_keys();

    if !core_keys.rotatable() {
      return Err(anyhow!("Core `private_key` must be pointing to file, for example 'file:/config/keys/core.key'").into());
    };
    // At once, before the Servers are read: refused whatever their
    // state (rotate_core_keys refuses it too).
    check_key_file_outside_docker_secrets(core_keys)?;

    let server_status_cache = server_status_cache();
    let servers =
      find_collect(&db_client().servers, Document::new(), None)
        .await
        .context("Failed to query servers from database")?
        .into_iter()
        .map(|server| async move {
          let state = server_status_cache
            .get(&server.id)
            .await
            .map(|s| s.state)
            .unwrap_or(ServerState::NotOk);
          (server, state)
        })
        .collect::<FuturesOrdered<_>>()
        .collect::<Vec<_>>()
        .await;

    let plan = CoreKeyRotationPlan::new(&servers, self.force)
      .map_err(|server| {
        anyhow!(
          "Server {} is NotOk, stopping key rotation (nothing changed). Pass `force: true` to continue anyways.",
          server.name
        )
      })?;

    let rotation =
      rotate_core_keys(core_keys, &plan, &PeripherySteps).await?;

    let mut log = String::new();
    for server in &plan.disabled {
      let _ = write!(
        &mut log,
        "\nSkipping {}: Server Disabled ⚙️",
        bold(&server.name)
      );
    }
    let disabled = plan
      .disabled
      .iter()
      .filter(|server| !server.template)
      .copied()
      .collect::<Vec<_>>();

    match rotation {
      CoreKeyRotation::Committed {
        next,
        prepared,
        cleanup_failed,
      } => {
        update.push_simple_log(
          "New Core Public Key",
          format!("New Public Key: {next}"),
        );
        for server in prepared {
          let _ = write!(
            &mut log,
            "\nRotated key for {} ✅",
            bold(&server.name)
          );
        }
        for (server, e) in cleanup_failed {
          let _ = write!(
            &mut log,
            "\n{}: wasn't told to drop the previous Core key ({e:#}). It drops it at Core's next login with the new key ⚠️",
            bold(&server.name)
          );
        }
        if !plan.unreachable.is_empty() {
          update.push_error_log(
            "Servers Not Reached",
            not_reached_log(
              "These Servers weren't reachable",
              &plan.unreachable,
              &next,
            ),
          );
        }
        if !disabled.is_empty() {
          update.push_simple_log(
            "Disabled Servers",
            not_reached_log(
              "These Servers are disabled",
              &disabled,
              &next,
            ),
          );
        }
      }
      CoreKeyRotation::Aborted {
        failed,
        abort_failed,
      } => {
        let mut reasons = String::from(PREPARE_FAILED);
        for (server, e) in failed {
          let _ = write!(
            &mut reasons,
            "\n\n{}: {}",
            bold(&server.name),
            format_serror(&e.into())
          );
        }
        update.push_error_log("Key Rotation Aborted", reasons);
        push_abort_failed_log(&mut log, abort_failed);
      }
      CoreKeyRotation::SwitchFailed {
        error,
        abort_failed,
      } => {
        update.push_error_log(
          "Key Rotation Aborted",
          format_serror(
            &error
              .context(
                "Every Server prepared, but Core failed to switch to its new key, so it keeps its key",
              )
              .into(),
          ),
        );
        push_abort_failed_log(&mut log, abort_failed);
      }
    }

    update.push_simple_log("Rotate Core Keys", log);
    update.finalize();
    update_update(update.clone()).await?;

    Ok(update)
  }
}

/// What an aborted Core key rotation says of the Servers which
/// couldn't prepare it, before each one's error: the ways out which
/// work. Core keeps its key, so there is no new key to add anywhere
/// yet.
const PREPARE_FAILED: &str = "These Servers couldn't prepare the rotation, so Core keeps its key (nothing changed). A Periphery older than Core doesn't know the request: upgrade it, or disable the Server for the rotation. A Periphery which pins Core's key inline in its config ('core_public_keys') can't take a next key: move its pin to a file, which rotations update (write Core's current public key to <root_directory>/keys/core.pub and remove 'core_public_keys', or set it to 'file:<path>'), or disable the Server for the rotation, then put Core's new key in its 'core_public_keys', restart its Periphery and enable the Server again.";

/// The Update log naming the Servers a committed Core key rotation
/// didn't reach (not reachable with `force`, or disabled), and what to
/// do for each: their Peripheries still pin the previous Core key
/// only, and refuse the new one.
///
/// `public_key` as Core tells its key, with the fingerprint of its
/// post-quantum key ([crate::config::pinned_public_key]). A Periphery
/// before v2.4 gets through a rotation with its Server disabled
/// ([PREPARE_FAILED]), and can't read the fingerprint: given the
/// whole key, it doesn't start, or trusts the next Core which
/// connects. Core doesn't know the version of a Periphery it doesn't
/// reach, so the log names both forms.
fn not_reached_log(
  why: &str,
  servers: &[&Server],
  public_key: &str,
) -> String {
  let before_v2_4 = match public_key
    .split_once(mogh_pki::pq::HYBRID_SEPARATOR)
  {
    Some((public_key, _)) => format!(
      " A Periphery before v2.4 can't read the part from the '.' on: give it only {public_key}."
    ),
    None => String::new(),
  };
  let mut log = format!(
    "{why}, so their Peripheries still pin the previous Core key and will refuse Core's new one. For each, put the new Core public key ({public_key}, also on the Settings page) where its Periphery pins Core's key: its Core public key file (by default <root_directory>/keys/core.pub, or the file its 'core_public_keys' names), or 'core_public_keys' itself when it holds the key inline.{before_v2_4} Then restart Periphery, and enable a disabled Server again:"
  );
  for server in servers {
    let _ = write!(&mut log, "\n{}", bold(&server.name));
  }
  log
}

/// Notes the prepared Servers an aborted Core key rotation couldn't
/// tell to forget the next key: harmless, nobody holds it, and the
/// next rotation replaces it.
fn push_abort_failed_log(
  log: &mut String,
  abort_failed: Vec<(&Server, anyhow::Error)>,
) {
  for (server, e) in abort_failed {
    let _ = write!(
      log,
      "\n{}: wasn't told to forget the aborted next Core key ({e:#}). Harmless: nobody holds it, and the next rotation replaces it ⚠️",
      bold(&server.name)
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// K-C-4: an aborted Core key rotation names the ways out which
  /// work for a Periphery pinning Core's key inline (a `file:` pin,
  /// or the Server disabled for the rotation), never a new key to add
  /// (Core keeps its key). The Servers it didn't reach get the new
  /// key in their pin file, or inline where they pin it inline.
  #[test]
  fn core_key_rotation_logs_name_the_ways_out() {
    for says in [
      "Core keeps its key",
      "inline",
      "<root_directory>/keys/core.pub",
      "'file:<path>'",
      "disable the Server for the rotation, then put Core's new key",
      "enable the Server again",
    ] {
      assert!(PREPARE_FAILED.contains(says), "{says}");
    }
    assert!(!PREPARE_FAILED.contains("add the new key"));

    let server = Server {
      name: String::from("edge-1"),
      ..Default::default()
    };
    let log =
      not_reached_log("These Servers are disabled", &[&server], "K");
    for says in [
      "(K, also on the Settings page)",
      "<root_directory>/keys/core.pub",
      "'core_public_keys' itself when it holds the key inline",
      "enable a disabled Server again",
      "edge-1",
    ] {
      assert!(log.contains(says), "{log}");
    }
    assert!(!log.contains("before v2.4"), "{log}");

    // Core's key is told with the fingerprint of its post-quantum
    // key, which a Periphery before v2.4 can't read.
    let log = not_reached_log(
      "These Servers are disabled",
      &[&server],
      "K.F",
    );
    for says in [
      "(K.F, also on the Settings page)",
      "A Periphery before v2.4 can't read the part from the '.' on: give it only K.",
    ] {
      assert!(log.contains(says), "{log}");
    }
  }

  /// K-C-1: in the rotation of all Servers' keys, a key file Periphery
  /// can't rotate where it is is a skip line with why, as a key given
  /// inline: the Update (and the daily job) doesn't fail. Only
  /// a rotation which failed does.
  #[test]
  fn key_files_which_cannot_be_rotated_are_skipped() {
    let mut update = Update::default();
    let mut log = String::new();
    record_server_key_rotation(
      &mut update,
      &mut log,
      "web-1",
      Ok(ServerKeyRotation::KeyFileNotRotatable(String::from(
        "Periphery can't write beside its key file",
      ))),
    );
    record_server_key_rotation(
      &mut update,
      &mut log,
      "web-2",
      Ok(ServerKeyRotation::NotRotatable),
    );
    record_server_key_rotation(
      &mut update,
      &mut log,
      "web-3",
      Ok(ServerKeyRotation::Rotated(String::from("K"))),
    );
    assert!(update.logs.is_empty());
    update.push_simple_log("Rotate Server Keys", log.clone());
    update.finalize();
    assert!(update.success);
    assert!(
      log.contains("Key File Not Rotatable ⚙️ Periphery can't write beside its key file"),
      "{log}"
    );
    assert!(log.contains("Private Key Given Inline"), "{log}");

    record_server_key_rotation(
      &mut update,
      &mut log,
      "web-4",
      Err(anyhow!("no response")),
    );
    assert_eq!(
      update.logs.last().unwrap().stage,
      "Key Rotation Failure"
    );
    update.finalize();
    assert!(!update.success);
  }

  /// O-K-18: in the rotation of all Servers' keys, a Server whose
  /// Periphery runs a version before v2.4 is a skip line with how
  /// Core knows: no "Key Rotation Failure" every day for a Periphery
  /// which can't rotate.
  #[test]
  fn peripheries_before_v2_4_are_skipped() {
    let mut update = Update::default();
    let mut log = String::new();
    record_server_key_rotation(
      &mut update,
      &mut log,
      "web-1",
      Ok(ServerKeyRotation::PeripheryBeforeV2_4(String::from(
        "it reported version 2.3.4",
      ))),
    );
    assert!(update.logs.is_empty());
    assert!(
      log.contains("Periphery Before v2.4 ⚙️ It can't rotate its keys (it reported version 2.3.4)"),
      "{log}"
    );
    update.push_simple_log("Rotate Server Keys", log);
    update.finalize();
    assert!(update.success);
  }
}
