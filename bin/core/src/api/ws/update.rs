use std::time::Duration;

use axum::{
  extract::{WebSocketUpgrade, ws::Message},
  response::IntoResponse,
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use mogh_auth_server::request_ip::RequestIp;
use mogh_error::serialize_error;
use serde_json::json;
use tokio::{select, time::Instant};
use tokio_util::sync::CancellationToken;

use crate::{
  auth::check_open_session, helpers::channel::update_channel,
};

/// The largest message a client can send on the update socket, read
/// before the login: the login itself, after it only Close.
const MAX_UPDATE_MESSAGE_BYTES: usize = 64 * 1024;

/// How often a socket checks its login session again while
/// updates flow (every keep-alive ping too, when none do). An update
/// is broadcast on every stage of every execution, so checking before
/// each one cost every socket a query per update.
const RECHECK_INTERVAL: Duration = Duration::from_secs(10);

pub async fn handler(
  RequestIp(ip): RequestIp,
  ws: WebSocketUpgrade,
) -> impl IntoResponse {
  // handle http -> ws updgrade
  ws.max_message_size(MAX_UPDATE_MESSAGE_BYTES)
    .max_frame_size(MAX_UPDATE_MESSAGE_BYTES)
    .on_upgrade(move |socket| async move {
    let Some((client_socket, session)) =
      super::user_ws_login(socket, ip).await
    else {
      return;
    };

    // get a reveiver for internal update messages,
    // only once the client is logged in.
    let mut receiver = update_channel().receiver.resubscribe();

    let (mut ws_sender, mut ws_reciever) = client_socket.split();

    let cancel = CancellationToken::new();
    let cancel_clone = cancel.clone();

    tokio::spawn(async move {
      let mut keep_alive =
        tokio::time::interval(super::WS_KEEP_ALIVE_INTERVAL);
      let mut checked_at = Instant::now();
      loop {
        // poll for updates off the receiver / await cancel / send keep-alive ping.
        let (update, recheck) = select! {
          _ = cancel_clone.cancelled() => break,
          _ = keep_alive.tick() => {
            if ws_sender.send(Message::Ping(Bytes::new())).await.is_err() {
              cancel_clone.cancel();
              break;
            }
            (None, true)
          }
          update = receiver.recv() => match update {
            Ok(update) => {
              (Some(update), checked_at.elapsed() >= RECHECK_INTERVAL)
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
              warn!(
                "Update websocket for user {} lagged, skipped {skipped} updates",
                session.user_id
              );
              continue;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
              cancel_clone.cancel();
              break;
            }
          }
        };

        // Every few seconds, verify the login session is
        // still valid, and kill the connection if not. Also if that
        // can't be told: the client connects and logs in again.
        if recheck {
          match check_open_session(&session).await {
            Ok(()) => checked_at = Instant::now(),
            Err(e) => {
              if let Some(refusal) = refusal(&e) {
                let _ = ws_sender.send(refusal).await;
              }
              let _ = ws_sender.close().await;
              return;
            }
          }
        }

        let Some(update) = update else {
          continue;
        };

        let _ = ws_sender
          .send(Message::text(serde_json::to_string(&update).unwrap()))
          .await;
      }
    });

    // Handle messages from the client.
    // After login, only handles close message.
    while let Some(msg) = ws_reciever.next().await {
      match msg {
        Ok(msg) => {
          if let Message::Close(_) = msg {
            cancel.cancel();
            return;
          }
        }
        Err(_) => {
          cancel.cancel();
          return;
        }
      }
    }
    })
}

/// Tells the client that its login is no longer valid, which logs the
/// user out. None when the check only failed, eg. as the database
/// didn't answer for a moment.
fn refusal(e: &mogh_error::Error) -> Option<Message> {
  if e.status.is_server_error() {
    warn!("Failed to check the login of a websocket | {:#}", e.error);
    return None;
  }
  let msg = serialize_error(&e.error);
  let refusal = json!({ "type": "INVALID_USER", "msg": msg });
  Some(Message::text(refusal.to_string()))
}

#[cfg(test)]
mod tests {
  use anyhow::anyhow;
  use mogh_error::{AddStatusCodeError as _, StatusCode};

  use super::*;

  #[test]
  fn only_a_refused_login_logs_the_user_out() {
    let refused = anyhow!("The session has ended. Log in again.")
      .status_code(StatusCode::UNAUTHORIZED);
    let Some(Message::Text(message)) = refusal(&refused) else {
      panic!("no message");
    };
    assert!(message.contains(r#""type":"INVALID_USER""#));
    assert!(message.contains("Log in again"), "{message}");

    let failed = crate::auth::authentication_failed(anyhow!(
      "Server selection timeout"
    ));
    assert_eq!(refusal(&failed), None);
  }
}
