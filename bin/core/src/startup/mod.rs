use std::str::FromStr;

use anyhow::Context;
use database::mungos::{
  find::find_collect,
  mongodb::bson::{doc, oid::ObjectId, to_bson, to_document},
};
use futures_util::future::join_all;
use komodo_client::entities::{
  ResourceTarget,
  alert::{Alert, AlertDataVariant},
  config::core::CoreConfig,
  komodo_timestamp,
  server::{PartialServerConfig, Server, ServerInfo},
  update::Log,
  user::system_user,
};
use mogh_auth_server::middleware::verify_api_key_secret_async;

use crate::{
  api::write::server::create_server,
  auth::{self, KomodoAuthImpl, accounts},
  config::core_config,
  helpers::status::NotFound,
  jobs,
  monitor::job_finished,
  network, resource,
  state::db_client,
};

mod upgrade;

pub use upgrade::upgrade_to_v3;

/// This function should be run on startup,
/// after the db client has been initialized
pub async fn on_startup() {
  // Configure manual network interface if specified
  network::configure_internet_gateway().await;

  // Run legacy database fixes
  tokio::join!(
    v2_init_missing_server_info(),
    remove_legacy_passkeys(),
  );

  // Standard startup tasks
  tokio::join!(
    in_progress_update_cleanup(),
    open_alert_cleanup(),
    ensure_first_server(),
    async {
      ensure_init_admin(core_config()).await;
      warn_example_init_admin_password().await;
      if let Err(e) = accounts::check_on_startup().await {
        error!("Failed to check who can log in | {e:#}");
      }
    },
  );
}

/// The default `init_admin_password`, which anyone can look up.
const EXAMPLE_INIT_ADMIN_PASSWORD: &str = "changeme";

/// Warns while the init admin user can still log in with the example
/// password: anyone reaching Komodo could log in as super admin.
/// Checked against the user's password hash, as the password is
/// usually changed in the UI, not in the config.
async fn warn_example_init_admin_password() {
  let config = core_config();
  let Some(username) = &config.init_admin_username else {
    return;
  };
  let user = match db_client()
    .users
    .find_one(doc! { "username": username })
    .await
  {
    Ok(Some(user)) => user,
    Ok(None) => return,
    Err(e) => {
      warn!(
        "Failed to query the init admin user to check its password | {e:#}"
      );
      return;
    }
  };
  // A disabled user can't log in.
  if !user.enabled {
    return;
  }
  let Some(hashed_password) = user.hashed_password() else {
    return;
  };
  if is_example_init_admin_password(hashed_password).await {
    warn!(
      "The init admin user ('init_admin_username') still logs in with the example password '{EXAMPLE_INIT_ADMIN_PASSWORD}'. Anyone who can reach Komodo can log in with it as super admin: change the password now."
    );
  }
}

async fn in_progress_update_cleanup() {
  // The UI knows by "may have been deleted" that a cleanup's result is
  // unknown: `cleanupResult` in `ui/src/lib/disk.ts`.
  let log = Log::error(
    "Komodo shutdown",
    String::from(
      "Komodo shutdown during execution. If this is a disk cleanup, items may have been deleted: a new scan shows what is left.",
    ),
  );
  let log = match to_document(&log)
    .context("Failed to serialize log to document")
  {
    Ok(log) => log,
    Err(e) => {
      error!("Failed to clean up in progress update | {e:#}");
      return;
    }
  };
  let interrupted_jobs = jobs::interrupted_runs()
    .await
    .inspect_err(|e| error!("{e:#}"))
    .unwrap_or_default();
  if let Err(e) = db_client()
    .updates
    .update_many(
      doc! { "status": "InProgress" },
      doc! {
        "$set": {
          "status": "Complete",
          "success": false,
          "end_ts": komodo_timestamp(),
        },
        "$push": {
          "logs": log
        }
      },
    )
    .await
  {
    error!(
      "Failed to clean up in progress updates on startup | {e:?}"
    )
  }
  for (job, update) in interrupted_jobs {
    job_finished(job, Ok(update)).await;
  }
}

/// Run on startup, ensure open alerts pointing to invalid resources are closed.
async fn open_alert_cleanup() {
  let db = db_client();
  let Ok(alerts) =
    find_collect(&db.alerts, doc! { "resolved": false }, None)
      .await
      .inspect_err(|e| {
        error!(
          "failed to list all alerts for startup open alert clean up | {e:?}"
        )
      })
  else {
    return;
  };
  let futures = alerts.into_iter().map(|alert| async move {
    if !server_gone(monitored_server(&alert)?).await {
      return None;
    }
    ObjectId::from_str(&alert.id)
      .inspect_err(|e| {
        warn!(
          "failed to clean up alert - id is invalid ObjectId | {e:?}"
        )
      })
      .ok()
  });
  let to_update_ids = join_all(futures)
    .await
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
  if to_update_ids.is_empty() {
    return;
  }
  if let Err(e) = db
    .alerts
    .update_many(
      doc! { "_id": { "$in": to_update_ids } },
      doc! { "$set": {
        "resolved": true,
        "resolved_ts": komodo_timestamp()
      } },
    )
    .await
  {
    error!(
      "failed to clean up invalid open alerts on startup | {e:#}"
    )
  }
}

/// The Server of an open alert of a kind the monitoring derives again
/// (its disks, that it is offline) or used to (its other states): the
/// startup cleanup resolves it when that Server is gone, as nothing
/// would resolve it then. None for every other open alert, which is
/// left open until an admin closes it: eg. one a feature removed since
/// opened.
fn monitored_server(alert: &Alert) -> Option<&str> {
  use AlertDataVariant::*;
  match AlertDataVariant::from(&alert.data) {
    ServerUnreachable
    | ServerDockerUnavailable
    | ServerCpu
    | ServerMem
    | ServerDisk
    | ServerVersionMismatch => {}
    // The next successful run of the job resolves its alert.
    None | Test | JobFailed | Removed => return Option::None,
  };
  match &alert.target {
    ResourceTarget::Server(id) => Some(id),
    _ => Option::None,
  }
}

/// Whether the Server of an open alert no longer exists. A failed
/// query (eg. the database briefly unavailable) isn't a deleted one.
async fn server_gone(id: &str) -> bool {
  match resource::get::<Server>(id).await {
    Ok(_) => false,
    Err(e) => e.downcast_ref::<NotFound>().is_some(),
  }
}

/// Ensures a first Server exists with the defined address.
async fn ensure_first_server() {
  let config = core_config();
  if config.first_server_name.is_none()
    && config.first_server_address.is_none()
  {
    // If neither defined, early return
    return;
  }
  // If any Server exists, exit early.
  let Ok(None) = db_client()
    .servers
    .find_one(resource::known::<Server>(None))
    .await
    .inspect_err(|e| {
      error!(
        "Failed to initialize first Server. Failed to query db. {e:?}"
      )
    })
  else {
    return;
  };
  let name = config.first_server_name.as_deref().unwrap_or("Local");
  if let Err(e) = create_server(
    name,
    PartialServerConfig {
      address: config.first_server_address.clone(),
      enabled: Some(true),
      ..Default::default()
    },
    None,
    system_user(),
  )
  .await
  {
    error!(
      "Failed to initialize first Server. Failed to create it. {:#}",
      e.error
    );
  }
}

/// Creates the init admin user if set in the config, as long as no
/// user exists. One which can't be created is logged, with what to
/// change, and the next start tries again. Until then nobody can log
/// in: a sign up stays refused ([accounts::may_sign_up]).
pub(crate) async fn ensure_init_admin(config: &CoreConfig) {
  let Some(username) = &config.init_admin_username else {
    return;
  };
  match accounts::none_stored().await {
    Ok(true) => {}
    Ok(false) => return,
    Err(e) => {
      error!(
        "Failed to check whether the init admin user has to be created. The next start tries again | {e:#}"
      );
      return;
    }
  }
  info!("Creating init admin user...");
  match auth::create_init_admin(username, &config.init_admin_password)
    .await
  {
    Ok(()) => info!("Successfully created init admin user."),
    Err(e) => error!(
      "Nobody can log in: the admin '{username}' couldn't be created. Correct 'init_admin_username' (KOMODO_INIT_ADMIN_USERNAME) or 'init_admin_password' (KOMODO_INIT_ADMIN_PASSWORD) and restart Core | {e:#}"
    ),
  }
}

/// Whether the password hash is the one of the example
/// init admin password.
async fn is_example_init_admin_password(
  hashed_password: &str,
) -> bool {
  // The public bcrypt verification, run off the async runtime.
  verify_api_key_secret_async(
    &KomodoAuthImpl,
    EXAMPLE_INIT_ADMIN_PASSWORD.to_string(),
    Some(hashed_password.to_string()),
  )
  .await
  .is_ok()
}

/// v2.4 removes the legacy passkey login to Periphery, and with it
/// the `passkey` of Servers. Removes the ones still stored (in
/// plaintext when written before v2.4), so the unused credentials
/// don't stay on the database.
async fn remove_legacy_passkeys() {
  let servers = &db_client().servers;
  let remove = async {
    // Every Server stored the field, mostly empty: only the ones
    // which held a passkey are worth a log line.
    let held = servers
      .count_documents(doc! {
        "config.passkey": { "$exists": true, "$nin": ["", null] },
      })
      .await?;
    servers
      .update_many(
        doc! { "config.passkey": { "$exists": true } },
        doc! { "$unset": { "config.passkey": "" } },
      )
      .await?;
    anyhow::Ok(held)
  };
  match remove.await {
    Ok(0) => {}
    Ok(held) => info!(
      "Removed the passkey of {held} Server(s) from the database: the passkey login to Periphery was removed in v2.4"
    ),
    Err(e) => error!(
      "Failed to remove the legacy Server passkeys from the database | {e:#}"
    ),
  }
}

/// v2 adds ServerInfo to ServerSchema.
/// Need to ensure it is initialized from null to avoid de/serialization issues.
async fn v2_init_missing_server_info() {
  let default_server_info = match to_bson(&ServerInfo::default()) {
    Ok(info) => info,
    Err(e) => {
      error!("Failed to serialize ServerInfo to bson | {e:?}");
      return;
    }
  };
  if let Err(e) = db_client()
    .servers
    .update_many(
      doc! { "info": null },
      doc! { "$set": { "info": default_server_info } },
    )
    .await
  {
    error!("Failed to migrate ServerInfo to v2 | {e:?}");
  }
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::{
    alert::AlertData,
    update::{Update, UpdateStatus},
  };

  use crate::state::init_test_db_client;

  use super::*;

  /// Without an end, the UI shows an update as ongoing.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn an_interrupted_update_failed_and_has_an_end() {
    let db = init_test_db_client("startup_interrupted").await;
    let update = |status, success, end_ts| Update {
      id: ObjectId::new().to_hex(),
      start_ts: 1000,
      status,
      success,
      end_ts,
      ..Default::default()
    };
    let interrupted = update(UpdateStatus::InProgress, false, None);
    let done = update(UpdateStatus::Complete, true, Some(2000));
    db.updates.insert_many([&interrupted, &done]).await.unwrap();

    let started = komodo_timestamp();
    in_progress_update_cleanup().await;
    let stored = async |id: &str| {
      db.updates
        .find_one(doc! { "_id": ObjectId::from_str(id).unwrap() })
        .await
        .unwrap()
        .unwrap()
    };
    let interrupted = stored(&interrupted.id).await;
    assert_eq!(interrupted.status, UpdateStatus::Complete);
    assert!(!interrupted.success);
    assert_eq!(interrupted.logs.len(), 1);
    let end_ts = interrupted.end_ts.expect("no end");
    assert!((started..=komodo_timestamp()).contains(&end_ts));
    let done = stored(&done.id).await;
    assert!(done.success && done.logs.is_empty());
    assert_eq!(done.end_ts, Some(2000));
  }

  /// K4-1: the startup cleanup resolves only the open alerts the
  /// monitoring derives again, once their resource is gone; one of a
  /// removed kind (a failed AWS builder termination, on the System
  /// target) stays open.
  #[test]
  fn only_monitored_alerts_are_cleaned_up_on_startup() {
    let alert = |target: ResourceTarget, data: AlertData| Alert {
      target,
      data,
      ..Default::default()
    };
    let server = || ResourceTarget::Server(String::from("server-1"));
    let unreachable = || AlertData::ServerUnreachable {
      id: String::from("server-1"),
      name: String::from("web-1"),
      region: None,
      err: None,
      unwatched: false,
    };
    assert_eq!(
      monitored_server(&alert(server(), unreachable())),
      Some("server-1")
    );
    // K-B-6: re-derived by the monitoring as well.
    assert_eq!(
      monitored_server(&alert(
        server(),
        AlertData::ServerDockerUnavailable {
          id: String::from("server-1"),
          name: String::from("web-1"),
          region: None,
          err: None,
        },
      )),
      Some("server-1")
    );
    // Kept open whatever the target: never re-derived.
    let termination = || AlertData::Removed {
      r#type: String::from("AwsBuilderTerminationFailed"),
      data: serde_json::json!({
        "instance_id": "i-0123",
        "message": "UnauthorizedOperation",
      }),
    };
    assert_eq!(
      monitored_server(&alert(
        ResourceTarget::system(),
        termination()
      )),
      None
    );
    assert_eq!(
      monitored_server(&alert(server(), termination())),
      None
    );
    assert_eq!(
      monitored_server(&alert(
        ResourceTarget::Removed {
          r#type: String::from("Build"),
          id: String::from("build-1"),
        },
        AlertData::Removed {
          r#type: String::from("Custom"),
          data: serde_json::json!({
            "message": "custom",
            "details": "",
          }),
        },
      )),
      None
    );
    // A monitored kind on a target it isn't about is left alone too.
    assert_eq!(
      monitored_server(&alert(
        ResourceTarget::system(),
        unreachable()
      )),
      None
    );
  }

  #[tokio::test]
  async fn the_example_init_admin_password_is_recognized() {
    let example =
      database::hash_password(EXAMPLE_INIT_ADMIN_PASSWORD).unwrap();
    assert!(is_example_init_admin_password(&example).await);
    let changed =
      database::hash_password("a-real-password-for-admin").unwrap();
    assert!(!is_example_init_admin_password(&changed).await);
    // Not a hash at all.
    assert!(!is_example_init_admin_password("changeme").await);
  }
}
