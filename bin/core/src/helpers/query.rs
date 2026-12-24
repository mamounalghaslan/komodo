use std::{
  str::FromStr,
  sync::{Mutex, OnceLock},
};

use anyhow::Context;
use database::{
  MONITOR_SETTINGS_ID,
  mungos::mongodb::bson::{Document, doc, oid::ObjectId},
};
use komodo_client::entities::{
  monitor_settings::MonitorSettings,
  server::{Server, ServerState},
  user::{User, admin_service_user},
};

use crate::{
  helpers::status::{NotFoundContext as _, conflict},
  state::{db_client, server_status_cache},
};

/// The disk limits, alerts and job settings, the defaults while
/// nothing was changed.
pub async fn get_monitor_settings() -> anyhow::Result<MonitorSettings>
{
  let settings = db_client()
    .settings
    .find_one(doc! { "_id": MONITOR_SETTINGS_ID })
    .await
    .context("Failed to query db for the monitor settings")?;
  let settings = settings.unwrap_or_default();
  *last_monitor_settings().lock().unwrap() = settings.clone();
  Ok(settings)
}

/// The settings as they were last read, for when the database can't be
/// reached. The jobs read them every second.
pub fn last_monitor_settings() -> &'static Mutex<MonitorSettings> {
  static LAST: OnceLock<Mutex<MonitorSettings>> = OnceLock::new();
  LAST.get_or_init(Default::default)
}

/// `user`: id or username.
pub async fn get_user(user: &str) -> anyhow::Result<User> {
  if let Some(user) = admin_service_user(user) {
    return Ok(user);
  }
  db_client()
    .users
    .find_one(id_or_username_filter(user))
    .await
    .context("Failed to query mongo for user")?
    .with_not_found_context(|| {
      format!("No user found matching '{user}'")
    })
}

/// The Server state as computed for the server list items,
/// from the in memory status cache.
pub async fn get_cached_server_state(id: &String) -> ServerState {
  server_status_cache()
    .get(id)
    .await
    .map(|status| status.state)
    .unwrap_or_default()
}

pub fn id_or_name_filter(id_or_name: &str) -> Document {
  match ObjectId::from_str(id_or_name) {
    Ok(id) => doc! { "_id": id },
    Err(_) => doc! { "name": id_or_name },
  }
}

pub fn id_or_username_filter(id_or_username: &str) -> Document {
  match ObjectId::from_str(id_or_username) {
    Ok(id) => doc! { "_id": id },
    Err(_) => doc! { "username": id_or_username },
  }
}

/// The refusal of a request which needs the Server reachable, while
/// it is NotOk or Disabled: a `409` (a state the Server is in, which
/// a retry once it is reachable doesn't meet), not a failure of Core
/// (`500`). `what` names the request, eg. "inspect container". The
/// one form of this refusal: [check_server_reachable] and the other
/// state checks build it here.
pub fn server_unavailable(
  what: &str,
  server_name: &str,
  state: ServerState,
) -> anyhow::Error {
  let state = match state {
    ServerState::Ok => "reachable",
    ServerState::NotOk => "not reachable",
    ServerState::Disabled => "disabled",
  };
  conflict(format!(
    "Cannot {what}: Server '{server_name}' is {state}"
  ))
}

/// Refuses `what` on `server` ([server_unavailable], `409`) unless its
/// state in the status cache (as the Server list shows it) is Ok.
pub async fn check_server_reachable(
  server: &Server,
  what: &str,
) -> anyhow::Result<()> {
  match get_cached_server_state(&server.id).await {
    ServerState::Ok => Ok(()),
    state => Err(server_unavailable(what, &server.name, state)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// What every by id or name lookup (servers, alerters, users)
  /// filters with.
  #[test]
  fn ids_and_names_are_told_apart() {
    let id = ObjectId::new();
    assert_eq!(id_or_name_filter(&id.to_hex()), doc! { "_id": id });
    assert_eq!(id_or_name_filter("web-1"), doc! { "name": "web-1" });
    assert_eq!(
      id_or_username_filter(&id.to_hex()),
      doc! { "_id": id }
    );
    assert_eq!(
      id_or_username_filter("admin"),
      doc! { "username": "admin" }
    );
    // Not 24 hex digits: a name, whatever it looks like.
    assert_eq!(
      id_or_name_filter(&id.to_hex()[1..]),
      doc! { "name": &id.to_hex()[1..] }
    );
  }

  /// D-K15: a request which needs a reachable Server, refused as the
  /// Server is NotOk / Disabled (also before its first poll), answers
  /// `409`, with one message form; an Ok one goes on. A disabled
  /// Server's Periphery is refused the same way.
  #[tokio::test]
  async fn unreachable_servers_are_conflicts() {
    use crate::{
      helpers::status::marked_status, state::CachedServerStatus,
    };
    use mogh_error::StatusCode;
    let server = |id: &str| Server {
      id: format!("reachability-{id}"),
      name: id.to_string(),
      ..Default::default()
    };
    for (id, state) in [
      ("ok", ServerState::Ok),
      ("down", ServerState::NotOk),
      ("off", ServerState::Disabled),
    ] {
      let server = server(id);
      server_status_cache()
        .insert(
          server.id.clone(),
          CachedServerStatus {
            id: server.id.clone(),
            state,
            ..Default::default()
          }
          .into(),
        )
        .await;
    }
    check_server_reachable(&server("ok"), "inspect container")
      .await
      .unwrap();
    for (id, message) in [
      (
        "down",
        "Cannot inspect container: Server 'down' is not reachable",
      ),
      ("off", "Cannot inspect container: Server 'off' is disabled"),
      (
        "unpolled",
        "Cannot inspect container: Server 'unpolled' is not reachable",
      ),
    ] {
      let e =
        check_server_reachable(&server(id), "inspect container")
          .await
          .unwrap_err();
      assert_eq!(e.to_string(), message);
      assert_eq!(
        marked_status(e.into()).status,
        StatusCode::CONFLICT
      );
    }

    let mut disabled = server("periphery-off");
    disabled.config.enabled = false;
    let e = crate::helpers::periphery_client(&disabled)
      .await
      .err()
      .unwrap();
    assert_eq!(
      e.to_string(),
      "Cannot reach Periphery: Server 'periphery-off' is disabled"
    );
    assert_eq!(marked_status(e.into()).status, StatusCode::CONFLICT);
  }

  /// D-K15, the rest: the requests a user makes of a Server which
  /// called `periphery_client` without a state check (container logs,
  /// processes) refuse a NotOk Server with
  /// the `409`, before any connection is tried: it was the connection
  /// error, a `500` (as `periphery_client` still answers, for Core's
  /// own polling).
  #[tokio::test]
  async fn requests_of_an_unreachable_server_are_conflicts() {
    use crate::{
      helpers::{
        periphery_client, reachable_periphery_client,
        status::marked_status,
      },
      state::CachedServerStatus,
    };
    use mogh_error::StatusCode;
    // An enabled inbound Server (no address) whose Periphery isn't
    // connected.
    let mut server = Server {
      id: String::from("reachable-client-down"),
      name: String::from("edge-1"),
      ..Default::default()
    };
    server.config.enabled = true;
    server_status_cache()
      .insert(
        server.id.clone(),
        CachedServerStatus {
          id: server.id.clone(),
          state: ServerState::NotOk,
          ..Default::default()
        }
        .into(),
      )
      .await;
    let e = periphery_client(&server).await.err().unwrap();
    assert!(e.to_string().contains("is not connected"), "{e:#}");
    assert_eq!(
      marked_status(e.into()).status,
      StatusCode::INTERNAL_SERVER_ERROR
    );
    let e = reachable_periphery_client(&server, "get container log")
      .await
      .err()
      .unwrap();
    assert_eq!(
      e.to_string(),
      "Cannot get container log: Server 'edge-1' is not reachable"
    );
    assert_eq!(marked_status(e.into()).status, StatusCode::CONFLICT);
  }
}
