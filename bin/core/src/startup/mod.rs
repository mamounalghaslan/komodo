use std::{net::IpAddr, str::FromStr};

use anyhow::Context;
use database::mungos::{
  find::find_collect,
  mongodb::bson::{
    Document, doc, oid::ObjectId, to_bson, to_document,
  },
};
use futures_util::future::join_all;
use komodo_client::{
  api::write::{CreateBuilder, CreateServer},
  entities::{
    ResourceTarget,
    alert::{Alert, AlertDataVariant},
    builder::{PartialBuilderConfig, PartialServerBuilderConfig},
    config::core::CoreConfig,
    komodo_timestamp,
    server::{PartialServerConfig, Server, ServerInfo},
    update::Log,
    user::system_user,
  },
};
use mogh_auth_server::{
  api::login::local::sign_up_local_user,
  middleware::verify_api_key_secret_async,
};
use mogh_resolver::Resolve;

use crate::{
  api::write::WriteArgs, auth::KomodoAuthImpl, config::core_config,
  helpers::status::NotFound, network, resource, state::db_client,
};

mod external_logins;
mod init_admin;
mod upgrade;

pub use external_logins::migrate_v2_user_logins;
pub use upgrade::upgrade_to_v3;

/// The longest one of Core's git commands which reach the remote
/// (clone, fetch, pull, push) may take.
const CORE_GIT_NETWORK_TIMEOUT: std::time::Duration =
  std::time::Duration::from_secs(5 * 60);

/// This function should be run on startup,
/// after the db client has been initialized
pub async fn on_startup() {
  // Before anything clones or pulls a repo: one stuck git remote
  // must not hold up the refreshes of every other resource.
  git::set_network_timeout(CORE_GIT_NETWORK_TIMEOUT);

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
    ensure_first_server_and_builder(),
    async {
      ensure_init_admin(core_config()).await;
      warn_example_init_admin_password().await;
      // With the signing key of the init admin.
      crate::auth::signing_key::log_keys_without_post_quantum().await;
    },
    crate::auth::startup_checks(),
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
  // Without local auth, no password logs in.
  if !config.local_auth {
    return;
  }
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
  let log = Log::error(
    "Komodo shutdown",
    String::from(
      "Komodo shutdown during execution. If this is a build, the builder may not have been terminated. If this is a disk cleanup, items may have been deleted: a new scan shows what is left.",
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
  if let Err(e) = db_client()
    .updates
    .update_many(
      doc! { "status": "InProgress" },
      doc! {
        "$set": {
          "status": "Complete",
          "success": false,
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
/// (its disks) or used to (its other states): the startup cleanup
/// resolves it when that Server is gone, as nothing would resolve it
/// then. None for every other open alert, which is left open: eg. a
/// failed AWS builder termination, kept open until an admin closes
/// it, as the instance may still run (and be billed).
fn monitored_server(alert: &Alert) -> Option<&str> {
  use AlertDataVariant::*;
  match AlertDataVariant::from(&alert.data) {
    ServerUnreachable
    | ServerDockerUnavailable
    | ServerCpu
    | ServerMem
    | ServerDisk
    | ServerVersionMismatch => {}
    None
    | Test
    | AwsBuilderTerminationFailed
    | BuildFailed
    | RepoBuildFailed
    | Custom
    | Removed => return Option::None,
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

/// Ensures a default server / builder exists with the defined address
async fn ensure_first_server_and_builder() {
  let config = core_config();
  if config.first_server_name.is_none()
    && config.first_server_address.is_none()
  {
    // If neither defined, early return
    return;
  }
  // Maybe create first Server / Builder
  let db = db_client();
  // If any Server exists, exit early.
  let Ok(None) =
    db.servers.find_one(Document::new()).await.inspect_err(|e| {
      error!(
        "Failed to initialize first Server. Failed to query db. {e:?}"
      )
    })
  else {
    return;
  };
  // Use the same name for Server and Builder
  let name = config.first_server_name.as_deref().unwrap_or("Local");
  let server = match (CreateServer {
    name: name.to_string(),
    config: PartialServerConfig {
      address: config.first_server_address.clone(),
      enabled: Some(true),
      ..Default::default()
    },
    public_key: None,
  })
  .resolve(&WriteArgs {
    user: system_user().to_owned(),
    authenticated_at: None,
  })
  .await
  {
    Ok(server) => server,
    Err(e) => {
      error!(
        "Failed to initialize first Server. Failed to CreateServer. {:#}",
        e.error
      );
      return;
    }
  };
  // If any builder exists, exit early.
  let Ok(None) = db.builders
    .find_one(Document::new()).await
    .inspect_err(|e| error!("Failed to initialize 'first_builder' | Failed to query db | {e:?}")) else {
      return;
    };
  if let Err(e) = (CreateBuilder {
    // Same name as Server
    name: name.to_string(),
    config: PartialBuilderConfig::Server(
      PartialServerBuilderConfig {
        server_ids: Some(vec![server.id]),
      },
    ),
  })
  .resolve(&WriteArgs {
    user: system_user().to_owned(),
    authenticated_at: None,
  })
  .await
  {
    error!(
      "Failed to initialize 'first_builder' | Failed to CreateBuilder | {:#}",
      e.error
    );
  }
}

/// Creates the init admin user if set in the config, with its signing
/// key, as long as no user exists. One which can't be created is
/// logged, and the next start tries again.
async fn ensure_init_admin(config: &CoreConfig) {
  match db_client().users.find_one(Document::new()).await {
    Ok(None) => {}
    Ok(Some(_)) => return,
    Err(e) => {
      error!(
        "Failed to initialize the init admin user | Failed to query db | {e:?}"
      );
      return;
    }
  }
  if let Some(username) = &config.init_admin_username {
    // Its signing key settings are checked before the user is
    // created: a setting Core refuses creates neither, so a fixed
    // config and a restart give both (nothing is created once a
    // user exists). See [init_admin].
    let signing_key =
      match init_admin::InitAdminSigningKey::from_config(config)
        .map(init_admin::InitAdminSigningKey::validated)
        .transpose()
      {
        Ok(signing_key) => signing_key,
        Err(e) => {
          error!(
            "Failed to create the init admin user '{username}' and its \
          signing key: fix the 'init_admin_signing_key*' settings \
          (KOMODO_INIT_ADMIN_SIGNING_KEY*) and restart, or sign up \
          through the UI instead | {e:#}"
          );
          return;
        }
      };
    info!("Creating init admin user...");
    if let Err(e) = sign_up_local_user(
      &KomodoAuthImpl,
      IpAddr::from([127, 0, 0, 1]),
      username.to_string(),
      &config.init_admin_password,
    )
    .await
    {
      error!("Failed to create init admin user | {:#}", e.error);
      return;
    }
    match db_client()
      .users
      .find_one(doc! { "username": username })
      .await
      .context(
        "Failed to query database for init admin user after creation",
      ) {
      Ok(Some(user)) => {
        info!("Successfully created init admin user.");
        if let Some(signing_key) = signing_key {
          init_admin::create_init_admin_signing_key(
            username,
            user.id,
            signing_key,
          )
          .await;
        }
      }
      Ok(None) => {
        error!("Failed to find init admin user after creation");
      }
      Err(e) => {
        error!("{e:#}");
      }
    }
  } else if config.init_admin_signing_key.is_some() {
    warn!(
      "'init_admin_signing_key' is set, but 'init_admin_username' is \
      not, so no init admin user, and no signing key, is created: set \
      'init_admin_username' (KOMODO_INIT_ADMIN_USERNAME) to have both \
      created"
    );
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
/// the `passkey` of Servers and Url Builders. Removes the ones still
/// stored (in plaintext when written before v2.4), so the unused
/// credentials don't stay on the database.
async fn remove_legacy_passkeys() {
  let db = db_client();
  // Every Server / Url Builder stored the field, mostly empty:
  // only the ones which held a passkey are worth a log line.
  let holds_passkey = doc! { "$exists": true, "$nin": ["", null] };
  let (servers, builders) = tokio::join!(
    async {
      let held = db
        .servers
        .count_documents(
          doc! { "config.passkey": holds_passkey.clone() },
        )
        .await?;
      db.servers
        .update_many(
          doc! { "config.passkey": { "$exists": true } },
          doc! { "$unset": { "config.passkey": "" } },
        )
        .await?;
      anyhow::Ok(held)
    },
    async {
      let held = db
        .builders
        .count_documents(
          doc! { "config.params.passkey": holds_passkey.clone() },
        )
        .await?;
      db.builders
        .update_many(
          doc! { "config.params.passkey": { "$exists": true } },
          doc! { "$unset": { "config.params.passkey": "" } },
        )
        .await?;
      anyhow::Ok(held)
    },
  );
  for (kind, held) in [("Server", servers), ("Builder", builders)] {
    match held {
      Ok(0) => {}
      Ok(held) => info!(
        "Removed the passkey of {held} {kind}(s) from the database: the passkey login to Periphery was removed in v2.4"
      ),
      Err(e) => error!(
        "Failed to remove the legacy {kind} passkeys from the database | {e:#}"
      ),
    }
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
  use komodo_client::entities::alert::AlertData;

  use super::*;

  /// K4-1: the startup cleanup resolves only the open alerts the
  /// monitoring derives again, once their resource is gone; a failed
  /// AWS builder termination (on the System target) stays open.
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
    let termination = || AlertData::AwsBuilderTerminationFailed {
      instance_id: String::from("i-0123"),
      message: String::from("UnauthorizedOperation"),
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
        ResourceTarget::Build(String::from("build-1")),
        AlertData::Custom {
          message: String::from("custom"),
          details: String::new(),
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
