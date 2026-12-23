use std::net::IpAddr;

use anyhow::{Context, anyhow};
use axum::{
  Router,
  extract::ws::{self, WebSocket},
  routing::get,
};
use komodo_client::ws::WsLoginMessage;
use mogh_auth_server::RequestAuthentication;
use mogh_error::{AddStatusCode, AddStatusCodeError};
use mogh_rate_limit::WithFailureRateLimit;
use reqwest::StatusCode;

use crate::auth::{
  GENERAL_RATE_LIMITER, authenticate_session, session::Session,
};

mod update;

pub(super) const WS_KEEP_ALIVE_INTERVAL: std::time::Duration =
  std::time::Duration::from_secs(30);

/// How long a client has to send its login message after the
/// websocket opens, so unauthenticated sockets can't stay open.
const WS_LOGIN_TIMEOUT: std::time::Duration =
  std::time::Duration::from_secs(10);

pub fn router() -> Router {
  Router::new()
    .route("/update", get(update::handler))
    // Periphery facing
    .route("/periphery", get(crate::connection::server::handler))
}

/// Logs the socket in with its first message. Gives the login session,
/// which the socket checks again while open
/// ([check_open_session][crate::auth::check_open_session]).
async fn user_ws_login(
  mut socket: WebSocket,
  ip: IpAddr,
) -> Option<(WebSocket, Session)> {
  let res = async {
    let message =
      match tokio::time::timeout(WS_LOGIN_TIMEOUT, socket.recv())
        .await
        .context("Timed out waiting for the login message")
        .status_code(StatusCode::REQUEST_TIMEOUT)?
        .context("Failed to receive message over socket: Closed")
        .status_code(StatusCode::BAD_REQUEST)?
        .context("Failed to recieve message over socket: Error")
        .status_code(StatusCode::BAD_REQUEST)?
      {
        ws::Message::Text(utf8_bytes) => utf8_bytes.to_string(),
        ws::Message::Binary(bytes) => String::from_utf8(bytes.into())
          .context("Received invalid message bytes: Not UTF-8")
          .status_code(StatusCode::BAD_REQUEST)?,
        message => {
          return Err(
            anyhow!("Received invalid message: {message:?}")
              .status_code(StatusCode::BAD_REQUEST),
          );
        }
      };

    let WsLoginMessage::Jwt { jwt } =
      WsLoginMessage::from_json_str(&message)
        .context("Invalid login message")
        .status_code(StatusCode::BAD_REQUEST)?;
    authenticate_session(RequestAuthentication::Jwt(jwt)).await
  }
  // Best effort, like the auth server counts request authentication:
  // jwts can't be guessed, and a UI opens several sockets at once. An
  // ended session is marked uncounted, server errors are never
  // counted.
  .with_failure_rate_limit_using_ip(&GENERAL_RATE_LIMITER, &ip)
  .await;
  match res {
    Ok((_, session)) => {
      let _ = socket.send(ws::Message::text("LOGGED_IN")).await;
      Some((socket, session))
    }
    // Not logged in yet: like the other unauthenticated routes,
    // server errors carry no details (logged instead).
    Err(e) if e.status.is_server_error() => {
      warn!("Websocket login failed | {} | {:#}", e.status, e.error);
      let _ = socket
        .send(ws::Message::text(format!(
          "[{}]: {}",
          e.status,
          e.status.canonical_reason().unwrap_or("Server Error")
        )))
        .await;
      None
    }
    Err(e) => {
      let _ = socket
        .send(ws::Message::text(format!(
          "[{}]: {:#}",
          e.status, e.error
        )))
        .await;
      None
    }
  }
}

#[cfg(test)]
mod tests {
  use std::net::SocketAddr;

  use futures_util::{SinkExt as _, StreamExt as _};
  use tokio_tungstenite::tungstenite::Message;

  use super::*;

  /// The reply of the update socket to a first message of `len`
  /// bytes, None when it closes without one.
  async fn reply_to_message_of(len: usize) -> Option<String> {
    let app = Router::new().route("/update", get(update::handler));
    let listener =
      tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
      axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
      )
      .await
    });
    let (mut socket, _) =
      tokio_tungstenite::connect_async(format!("ws://{addr}/update"))
        .await
        .unwrap();
    let _ = socket.send(Message::text("x".repeat(len))).await;
    let reply = loop {
      match socket.next().await {
        Some(Ok(Message::Text(text))) => {
          break Some(text.to_string());
        }
        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
          break None;
        }
        Some(Ok(_)) => continue,
      }
    };
    server.abort();
    reply
  }

  /// The login message is read before any credential is checked: a
  /// large one is refused as it arrives, rather than buffered (up to
  /// 64 MiB by default, for the 10 s of the login timeout). A small
  /// one is read, and refused as no login.
  #[tokio::test]
  async fn update_sockets_refuse_large_messages() {
    let reply = reply_to_message_of(100).await.unwrap();
    assert!(reply.contains("Invalid login message"), "{reply}");
    let reply = reply_to_message_of(100 * 1024).await;
    assert!(
      !reply
        .as_deref()
        .is_some_and(|reply| reply.contains("Invalid login message")),
      "{reply:?}"
    );
  }
}
