use std::{
  net::{IpAddr, SocketAddr},
  str::FromStr,
  sync::{Arc, OnceLock},
  time::Duration,
};

use anyhow::{Context, anyhow};
use axum::{
  extract::{ConnectInfo, FromRequestParts, Query, WebSocketUpgrade},
  http::{HeaderMap, StatusCode, request::Parts},
  response::Response,
};
use database::mungos::mongodb::bson::{doc, oid::ObjectId};
use komodo_client::{
  api::write::CreateServer,
  entities::{
    komodo_timestamp,
    onboarding_key::OnboardingKey,
    server::{PartialServerConfig, Server},
    user::system_user,
  },
};
use mogh_auth_server::request_ip::{RequestIp, TrustedProxies};
use mogh_error::{AddStatusCode, AddStatusCodeError};
use mogh_pki::{
  PkiKind, SpkiPublicKey,
  pq::{HybridPublicKey, PinVerdict, PqFingerprint},
};
use mogh_rate_limit::{RateLimiter, WithFailureRateLimit as _};
use mogh_resolver::Resolve;
use periphery_client::{
  api::PeripheryConnectionQuery,
  transport::{EncodedTransportMessage, LoginMessage},
};
use tracing::Instrument;
use transport::{
  auth::{
    HeaderConnectionIdentifiers, LoginFlow, LoginFlowArgs,
    PublicKeyValidator, ServerLoginFlow, is_binding_failure,
    tried_no_key,
  },
  channel::BufferedReceiver,
  websocket::{
    Websocket,
    axum::{AxumWebsocket, limit_message_size},
    session::SessionWebsocket,
  },
};

use crate::{
  api::write::WriteArgs,
  config::{core_config, core_keys},
  helpers::{query::id_or_name_filter, refusal::Refusal},
  monitor::refresh_server_cache,
  resource::{self, KomodoResource},
  state::{db_client, periphery_connections},
};

use super::{
  LoginKeyStore, PeripheryConnection, PeripheryConnectionArgs,
  ServerKeys,
};

/// Refused Periphery logins allowed from one client ip (an IPv4
/// address, or an IPv6 /64) within [LOGIN_FAILURE_WINDOW]. Past it,
/// the client's logins are refused (`429`) before the upgrade, so
/// before any Server lookup, connection replacement, handshake or
/// `attempted_public_key` write, until failures leave the window.
///
/// Far above honest traffic, which must never reach it: a Periphery
/// waiting for its new key to be confirmed is refused at every retry
/// (every few seconds), and many Peripheries can share one NAT
/// address. Only tries with a key count: a Periphery before v2.4
/// without an onboarding key connects about once a second while its
/// Server is missing, disabled or has an address, and tries none
/// ([limited_onboarding_login]).
const MAX_LOGIN_FAILURES: usize = 300;
const LOGIN_FAILURE_WINDOW: Duration = Duration::from_secs(60);

/// Tries to connect allowed from one client ip within
/// [LOGIN_FAILURE_WINDOW], whatever comes of them. Past it, the
/// client is refused as past [MAX_LOGIN_FAILURES].
///
/// It bounds the Server lookups of the tries which are no refused
/// login: a Server which is connected already, a client which leaves
/// without trying a key. There is no key to guess with these, so it
/// is ten times as high.
const MAX_CONNECTION_TRIES: usize = 10 * MAX_LOGIN_FAILURES;

/// The failed Periphery login limiter, off with Core's
/// `auth_rate_limit_disabled`.
fn login_limiter() -> &'static RateLimiter {
  static LOGIN_LIMITER: OnceLock<Arc<RateLimiter>> = OnceLock::new();
  LOGIN_LIMITER.get_or_init(|| {
    RateLimiter::new(
      core_config().auth_rate_limit_disabled,
      MAX_LOGIN_FAILURES,
      LOGIN_FAILURE_WINDOW,
    )
  })
}

/// The limiter of the tries to connect, off with Core's
/// `auth_rate_limit_disabled` too.
fn connection_limiter() -> &'static RateLimiter {
  static CONNECTION_LIMITER: OnceLock<Arc<RateLimiter>> =
    OnceLock::new();
  CONNECTION_LIMITER.get_or_init(|| {
    RateLimiter::new(
      core_config().auth_rate_limit_disabled,
      MAX_CONNECTION_TRIES,
      LOGIN_FAILURE_WINDOW,
    )
  })
}

/// Refuses a client whose refused logins used up its budget, with
/// `429`, before the upgrade: checked by an attempt which can't fail,
/// so a refusal before the upgrade never counts.
async fn check_login_budget(
  limiter: &RateLimiter,
  ip: &IpAddr,
) -> mogh_error::Result<()> {
  async { mogh_error::Result::Ok(()) }
    .with_failure_rate_limit_using_ip(limiter, ip)
    .await
}

/// Counts a try to connect, or refuses it with `429` when the client
/// used up its budget of them. The limiter counts failures, so each
/// try is one.
async fn count_connection_try(
  limiter: &RateLimiter,
  ip: &IpAddr,
) -> mogh_error::Result<()> {
  let counted = async {
    mogh_error::Result::<()>::Err(
      anyhow!("Periphery connection try")
        .status_code(StatusCode::UNAUTHORIZED),
    )
  }
  .with_failure_rate_limit_using_ip(limiter, ip)
  .await;
  match counted {
    Err(e) if e.status == StatusCode::TOO_MANY_REQUESTS => Err(e),
    _ => Ok(()),
  }
}

/// Runs a login (the key checks, up to the client being either let
/// in or refused), a refusal counting against the client's budget.
/// Not run while the budget is used up. What follows a login which
/// went through (eg. a Server which can't be created) doesn't count.
///
/// Every refusal is a `401`: the limiter doesn't count server errors
/// (mogh_rate_limit 3), which the login's own errors would be.
async fn limited_login<T>(
  limiter: &RateLimiter,
  ip: &IpAddr,
  login: impl Future<Output = anyhow::Result<T>>,
) -> mogh_error::Result<T> {
  async { login.await.status_code(StatusCode::UNAUTHORIZED) }
    .with_strict_failure_rate_limit_using_ip(limiter, ip)
    .await
}

/// [limited_login] for the login Core offers a Periphery to onboard.
/// One without an onboarding key leaves, and comes back for as long
/// as its Server stays as it is. It tried no key, so that doesn't
/// count: it would use up the budget the other Peripheries behind
/// its address log in on.
async fn limited_onboarding_login<T>(
  limiter: &RateLimiter,
  ip: &IpAddr,
  login: impl Future<Output = anyhow::Result<T>>,
) -> mogh_error::Result<T> {
  async {
    login.await.map_err(|e| {
      let no_key = tried_no_key(&e);
      let e = e.status_code(StatusCode::UNAUTHORIZED);
      if no_key { e.uncounted() } else { e }
    })
  }
  .with_strict_failure_rate_limit_using_ip(limiter, ip)
  .await
}

/// Whether the peer of a request may set the host the Periphery login
/// binds (`X-Forwarded-Host`, and the scheme `X-Forwarded-Proto`): one
/// of Core's `trusted_proxies`, the rule [RequestIp] applies to
/// `X-Forwarded-For`. Any other peer could name its own host, and
/// relay the handshake of a Periphery which connected to it on to
/// Core.
pub struct ForwardedHostTrusted(pub bool);

impl<S: Send + Sync> FromRequestParts<S> for ForwardedHostTrusted {
  type Rejection = std::convert::Infallible;

  async fn from_request_parts(
    parts: &mut Parts,
    _: &S,
  ) -> Result<Self, Self::Rejection> {
    let peer = parts
      .extensions
      .get::<ConnectInfo<SocketAddr>>()
      .map(|info| info.0.ip());
    Ok(ForwardedHostTrusted(peer_trusted(
      peer,
      TrustedProxies::from_extensions(&parts.extensions),
    )))
  }
}

/// Whether `trusted_proxies` trust the socket `peer` (None: unknown,
/// never trusted, unless every peer is).
fn peer_trusted(
  peer: Option<IpAddr>,
  trusted_proxies: &TrustedProxies,
) -> bool {
  match (trusted_proxies, peer) {
    (TrustedProxies::All, _) => true,
    (_, None) => false,
    (trusted, Some(peer)) => trusted.trusts(peer.to_canonical()),
  }
}

/// Logs a Periphery login which failed on the host the handshake
/// binds ([is_binding_failure]) as a warning, naming the host each
/// side bound (the error holds Periphery's) and how to fix it. Other
/// failures are logged as `debug`, as before.
fn log_failed_login(
  ip: &IpAddr,
  server_query: &str,
  identifiers: &HeaderConnectionIdentifiers,
  e: &anyhow::Error,
) {
  if is_binding_failure(e) {
    warn!(
      "Periphery login from {ip} as Server {server_query} failed on the host the handshake binds: {} | {} | If Periphery connects through a reverse proxy, have it pass the Host header through unchanged (eg. nginx 'proxy_set_header Host $host;'), or list the proxy in Core's 'trusted_proxies' (KOMODO_TRUSTED_PROXIES) for its X-Forwarded-Host to be used",
      identifiers.binding_hint(),
      Refusal(e)
    );
  } else {
    debug!(
      "Refused Periphery login from {ip} as Server {server_query} | {}",
      Refusal(e)
    );
  }
}

/// Logs an onboarding login of a Periphery before v2.4 as a warning.
/// That version knows no session ([SessionWebsocket::legacy]), so
/// the public key it sends after the login, which Core stores for
/// the Server, crosses as it is: whoever sits between the two can
/// put its own in its place, as in every version before v2.4. The
/// connection of such a Periphery is logged the same way
/// ([super::PeripheryConnection::handle_socket]).
fn warn_onboarding_without_session<W: Websocket>(
  socket: &SessionWebsocket<W>,
  ip: &IpAddr,
  server_query: &str,
) {
  if socket.legacy() {
    warn!(
      "The Periphery at {ip} onboarding as Server {server_query} runs a version before v2.4, which doesn't encrypt the connection with the keys of the login: the public key it sends for the Server is protected by TLS alone. Update Periphery to v2.4 or newer."
    );
  }
}

pub async fn handler(
  Query(PeripheryConnectionQuery {
    server: server_query,
  }): Query<PeripheryConnectionQuery>,
  RequestIp(ip): RequestIp,
  ForwardedHostTrusted(forwarded_trusted): ForwardedHostTrusted,
  mut headers: HeaderMap,
  ws: WebSocketUpgrade,
) -> mogh_error::Result<Response> {
  async {
    check_login_budget(login_limiter(), &ip).await?;
    count_connection_try(connection_limiter(), &ip).await
  }
  .await
  .inspect_err(|e| {
    debug!(
      "Refused Periphery login from {ip} | {}",
      Refusal(&e.error)
    )
  })?;

  let identifiers = HeaderConnectionIdentifiers::extract(
    &mut headers,
    core_config().ssl_enabled,
    forwarded_trusted,
  )
  .status_code(StatusCode::UNAUTHORIZED)?;
  let ws = limit_message_size(ws);

  if server_query.is_empty() {
    return Err(
      anyhow!("Must provide non-empty server specifier")
        .status_code(StatusCode::UNAUTHORIZED),
    );
  }

  // Handle connection vs. onboarding flow.
  match Server::coll()
    .find_one(resource::known::<Server>(id_or_name_filter(
      &server_query,
    )))
    .await
    .context("Failed to query database for Server")?
  {
    Some(server) => {
      let connections = periphery_connections();

      // Ensure connected server can't get bumped off the connection.
      if let Some(existing_connection) = connections.get(&server.id).await
        && existing_connection.connected()
      {
        return Err(
          anyhow!("A Server '{server_query}' is already connected")
            .status_code(StatusCode::UNAUTHORIZED),
        );
      }

      if server.config.enabled && server.config.address.is_empty() {
        existing_server_handler(
          server_query,
          server,
          identifiers,
          ip,
          ws,
        )
        .await
      } else {
        refuse_existing_server_handler(
          server_query,
          identifiers,
          ip,
          ws,
        )
        .await
      }
    }
    None if ObjectId::from_str(&server_query).is_err() => {
      onboard_new_server_handler(server_query, identifiers, ip, ws)
        .await
    }
    None => Err(
      anyhow!("Must provide name based Server specifier for onboarding flow, name cannot be valid ObjectId (hex)")
        .status_code(StatusCode::UNAUTHORIZED),
    ),
  }
}

async fn existing_server_handler(
  server_query: String,
  server: Server,
  identifiers: HeaderConnectionIdentifiers,
  ip: IpAddr,
  ws: WebSocketUpgrade,
) -> mogh_error::Result<Response> {
  Ok(ws.on_upgrade(move |socket| async move {
    let mut socket = SessionWebsocket::new(AxumWebsocket(socket));

    // The key isn't kept any longer than the login: the connection
    // runs for as long as Periphery stays.
    let login = {
      let keys = Arc::clone(&core_keys().load());
      ExistingServerLogin {
        private_key: keys.private.as_str(),
        limiter: login_limiter(),
        keys: &ServerKeys,
      }
      .run(&mut socket, &server, &server_query, &identifiers, &ip)
      .await
    };
    let Some((connection, mut receiver)) = login else {
      return;
    };

    // Waits until after connection is handled then
    // force refreshes the server cache.
    tokio::spawn(async move {
      tokio::time::sleep(Duration::from_millis(100)).await;
      refresh_server_cache(&server, true).await;
    });

    connection.handle_socket(socket, &mut receiver).await
  }))
}

/// The login of a Periphery as an existing Server which is enabled
/// and has no address ([existing_server_handler]), with what it reads
/// and writes: Core's, or a test's.
struct ExistingServerLogin<'a, K> {
  /// Core's private key.
  private_key: &'a str,
  /// Counts the refused logins ([login_limiter]).
  limiter: &'a RateLimiter,
  /// The keys of the Server ([ServerKeys]).
  keys: &'a K,
}

impl<K: LoginKeyStore + Sync> ExistingServerLogin<'_, K> {
  /// Runs the login on `socket`. The connection of the Server, with
  /// its receiver, when Periphery logged in with the Server's key.
  ///
  /// Whoever knows the name of a Server can start a login of it, so
  /// the login runs on a connection of its own, which no request to
  /// the Server finds. Only a login which went through takes the
  /// place of the Server's connection
  /// ([super::PeripheryConnections::take_over]): one which fails, or
  /// never ends, leaves that connection and the other logins of the
  /// Server's Periphery as they are.
  async fn run<W: Websocket>(
    self,
    socket: &mut SessionWebsocket<W>,
    server: &Server,
    server_query: &str,
    identifiers: &HeaderConnectionIdentifiers,
    ip: &IpAddr,
  ) -> Option<(
    Arc<PeripheryConnection>,
    BufferedReceiver<EncodedTransportMessage>,
  )> {
    let ExistingServerLogin {
      private_key,
      limiter,
      keys,
    } = self;
    let query =
      format!("server={}", urlencoding::encode(server_query));

    if let Err(e) = socket
      .send_message(LoginMessage::OnboardingFlow(false))
      .await
      .context("Failed to send Login OnboardingFlow false message")
    {
      // Gone before the login: that tells nothing about the Server.
      debug!(
        "Periphery login from {ip} as Server {server_query} ended before it started | {e:#}"
      );
      return None;
    };

    debug!(
      host = identifiers.host(),
      query,
      sec_websocket_accept = identifiers.accept,
      resource_id = &server.id,
      "[PERIPHERY AUTH] Zero trust identifiers"
    );

    let (login, _) = PeripheryConnection::new(
      PeripheryConnectionArgs::from_server(server),
    );
    let span = info_span!(
      "PeripheryLogin",
      server_id = server.id,
      direction = "PeripheryToCore"
    );
    let logged_in = limited_login(limiter, ip, async {
      let key_login = login
        .login_with::<_, ServerLoginFlow>(
          keys,
          private_key,
          socket,
          identifiers.build(query.as_bytes()),
        )
        .instrument(span)
        .await;
      let Err(login_error) = key_login else {
        return Ok(());
      };
      if is_binding_failure(&login_error) {
        log_failed_login(ip, server_query, identifiers, &login_error);
      }
      let refused = anyhow!("{login_error:#}");
      leave_login_error(login.args.borrow(), login_error).await;
      Err(refused)
    })
    .await;
    if let Err(e) = logged_in {
      debug!(
        "Refused Periphery login from {ip} as Server {server_query} | {}",
        Refusal(&e.error)
      );
      return None;
    }

    let connections = periphery_connections();
    let (connection, receiver) = connections.take_over(&login).await;
    // A Server deleted during the login lost its connection before
    // this one took its place, so nothing would ever end it: the
    // database decides now. Deleted from here on, the Server finds
    // this connection, and ends it.
    match keys.stored(&server.id).await {
      Ok(Some(_)) => Some((connection, receiver)),
      Ok(None) => {
        connections.remove_if_current(&connection).await;
        debug!(
          "Dropped the login of Periphery {ip} as Server {server_query}: the Server was deleted meanwhile"
        );
        None
      }
      Err(e) => {
        connections.remove_if_current(&connection).await;
        debug!(
          "Dropped the login of Periphery {ip} as Server {server_query}: failed to check that the Server still exists | {e:#}"
        );
        None
      }
    }
  }
}

/// Keeps why the key login of a try was refused as the error the
/// Server shows ([super::PeripheryConnections::set_login_error]),
/// when the try sent a key: a client which sent none, or left before,
/// tells nothing about the Server's Periphery.
async fn leave_login_error(
  args: PeripheryConnectionArgs<'_>,
  login_error: anyhow::Error,
) {
  if !tried_no_key(&login_error) {
    periphery_connections()
      .set_login_error(args, login_error)
      .await;
  }
}

/// How long Core waits before it offers a Periphery to onboard.
///
/// A Periphery before v2.4 without an onboarding key leaves at the
/// offer and connects again at once, so this is all that slows it
/// down. Every version waits 2 seconds for the offer.
const ONBOARDING_OFFER_DELAY: Duration = Duration::from_secs(1);

/// Offers the Periphery to onboard, after [ONBOARDING_OFFER_DELAY].
async fn offer_onboarding<W: Websocket>(
  socket: &mut SessionWebsocket<W>,
) -> anyhow::Result<()> {
  tokio::time::sleep(ONBOARDING_OFFER_DELAY).await;
  socket
    .send_message(LoginMessage::OnboardingFlow(true))
    .await
    .context("Failed to send Login OnboardingFlow true message")
    .context("Server onboarding error")
}

/// Offers a Periphery to onboard, whose Server doesn't exist, is
/// disabled or has an address, and logs it in with its onboarding
/// key. None when that didn't go through, which is logged.
async fn onboarding_login<W: Websocket>(
  socket: &mut SessionWebsocket<W>,
  identifiers: &HeaderConnectionIdentifiers,
  ip: &IpAddr,
  server_query: &str,
  public_key_validator: OnboardingKeyValidator,
) -> Option<OnboardingKey> {
  if let Err(e) = offer_onboarding(socket).await {
    log_failed_login(ip, server_query, identifiers, &e);
    return None;
  }
  let query = format!("server={}", urlencoding::encode(server_query));
  limited_onboarding_login(
    login_limiter(),
    ip,
    ServerLoginFlow::login(LoginFlowArgs {
      socket,
      identifiers: identifiers.build(query.as_bytes()),
      private_key: core_keys().load().private.as_str(),
      public_key_validator,
    }),
  )
  .await
  .inspect_err(|e| {
    log_failed_login(ip, server_query, identifiers, &e.error)
  })
  .ok()
}

/// Refuses the Periphery of a Server which is disabled or has an
/// address, which Core connects to. It is offered to onboard, as if
/// there were no such Server: every version of Periphery waits after
/// that, and logs what the Server can be. An onboarding key it has is
/// refused, as it only adds Servers ([OnboardingKeyValidator]).
async fn refuse_existing_server_handler(
  server_query: String,
  identifiers: HeaderConnectionIdentifiers,
  ip: IpAddr,
  ws: WebSocketUpgrade,
) -> mogh_error::Result<Response> {
  Ok(ws.on_upgrade(move |socket| async move {
    let mut socket = SessionWebsocket::new(AxumWebsocket(socket));
    onboarding_login(
      &mut socket,
      &identifiers,
      &ip,
      &server_query,
      OnboardingKeyValidator {
        server_exists: true,
      },
    )
    .await;
  }))
}

/// Post onboarding login 1: receives the public key the Periphery
/// logs in with as the Server from now on ([server_public_key]). A
/// failure is logged, and what is no public key is told to the
/// Periphery too: `None` then.
async fn recv_server_public_key<W: Websocket>(
  socket: &mut SessionWebsocket<W>,
  server_query: &str,
) -> Option<String> {
  let public_key = match socket.recv_login_public_key().await {
    Ok(public_key) => public_key,
    Err(e) => {
      warn!(
        "Server {server_query} failed to onboard | failed to receive Server public key | {e:#}"
      );
      return None;
    }
  };
  match server_public_key(public_key.as_str()) {
    Ok(public_key) => Some(public_key),
    Err(e) => {
      warn!("Server {server_query} failed to onboard | {e:#}");
      if let Err(e) = socket.send_login_error(&e).await {
        warn!(
          "Server {server_query} onboarding notice | Failed to send onboarding error to Periphery | {e:#}"
        )
      }
      None
    }
  }
}

/// The public key a Periphery sent after its onboarding login, in
/// the form a Server keeps it ([PeripheryKey]): its X25519 key, with
/// the fingerprint of its post-quantum key behind it when it named
/// one (a Periphery from v2.4 on whose key carries one). It is the
/// Periphery's word, as the key itself: whoever holds the onboarding
/// key decides which Periphery the Server is. What is no public key
/// is refused, never stored: it could match no login.
fn server_public_key(public_key: &str) -> anyhow::Result<String> {
  HybridPublicKey::parse(PkiKind::Mutual, public_key)
    .map(|key| key.to_string())
    .context(
      "Periphery sent a Server public key which is no X25519 public key",
    )
}

async fn onboard_new_server_handler(
  server_query: String,
  identifiers: HeaderConnectionIdentifiers,
  ip: IpAddr,
  ws: WebSocketUpgrade,
) -> mogh_error::Result<Response> {
  Ok(ws.on_upgrade(move |socket| async move {
    let mut socket = SessionWebsocket::new(AxumWebsocket(socket));
    let login = onboarding_login(
      &mut socket,
      &identifiers,
      &ip,
      &server_query,
      OnboardingKeyValidator {
        server_exists: false,
      },
    );
    let Some(onboarding_key) = login.await else {
      return;
    };
    warn_onboarding_without_session(&socket, &ip, &server_query);

    // Post onboarding login 1: Receive public key
    let Some(public_key) =
      recv_server_public_key(&mut socket, &server_query).await
    else {
      return;
    };

    if let Err(e) =
      add_onboarded_server(&onboarding_key, server_query, public_key)
        .await
    {
      warn!("{e:#}");
      if let Err(e) = socket
        .send_login_error(&e)
        .await
        .context("Failed to send Server creation failed to client")
      {
        // Log additional error
        warn!("{e:#}");
      }
      return;
    }

    if let Err(e) = socket
      .send_message(LoginMessage::Success)
      .await
      .context("Failed to send Login Onboarding Successful message")
    {
      // Log additional error
      warn!("{e:#}");
    }

    // Server created, close and trigger reconnect
    // and handling using existing server handler.
    let _ = socket.close().await;
  }))
}

/// Adds the Server of a Periphery which logged in with
/// `onboarding_key`.
///
/// A key adds one Server: it is switched off before the Server is
/// created, by the one of several Peripheries which gets to it first.
/// On again when that fails without a Server to show for it: the
/// Periphery tries again. With one, which has both the name and the
/// Periphery's key, it is the Server this key added (its creation can
/// fail after that), and the key is used up.
async fn add_onboarded_server(
  onboarding_key: &OnboardingKey,
  server_query: String,
  public_key: String,
) -> anyhow::Result<()> {
  let keys = &db_client().onboarding_keys;
  let this_key = doc! { "public_key": &onboarding_key.public_key };
  let claimed = keys
    .update_one(
      doc! {
        "public_key": &onboarding_key.public_key,
        "enabled": true,
        "onboarded": [],
      },
      doc! { "$set": { "enabled": false } },
    )
    .await
    .context("Failed to use the Server onboarding key on database")?;
  if claimed.matched_count == 0 {
    return Err(unusable_onboarding_key());
  }
  let created =
    create_onboarded_server(server_query.clone(), public_key.clone())
      .await;
  let change = match &created {
    Ok(server_id) => doc! { "$push": { "onboarded": server_id } },
    Err(_) => match server_added(&server_query, &public_key).await {
      Ok(false) => doc! { "$set": { "enabled": true } },
      Ok(true) => return created.map(|_| ()),
      Err(e) => {
        warn!("The Server onboarding key stays switched off | {e:#}");
        return created.map(|_| ());
      }
    },
  };
  if let Err(e) = keys.update_one(this_key, change).await {
    warn!("Failed to update the Server onboarding key | {e:#}");
  }
  created.map(|_| ())
}

/// Whether there is a Server with this name and this Periphery key
/// (in the form of [server_public_key]). One with only the name, or
/// only the key, was there before, and is why the creation failed.
async fn server_added(
  name: &str,
  public_key: &str,
) -> anyhow::Result<bool> {
  let key = HybridPublicKey::parse(PkiKind::Mutual, public_key)?;
  let added = db_client()
    .servers
    .count_documents(doc! {
      "name": Server::validated_name(name),
      "info.public_key": key.public_key.as_str(),
    })
    .await
    .context("Failed to query the database for the Server")?;
  Ok(added > 0)
}

fn unusable_onboarding_key() -> anyhow::Error {
  anyhow!(
    "This onboarding key can't add a Server: it works once, for a day. Create a new one in Komodo"
  )
}

async fn create_onboarded_server(
  server_query: String,
  public_key: String,
) -> anyhow::Result<String> {
  let server = CreateServer {
    name: server_query,
    config: PartialServerConfig {
      enabled: Some(true),
      ..Default::default()
    },
    public_key: Some(public_key),
  }
  .resolve(&WriteArgs {
    user: system_user().to_owned(),
  })
  .await
  .map_err(|e| e.error)
  .context("Server onboarding flow failed at Server creation")?;
  Ok(server.id)
}

struct OnboardingKeyValidator {
  /// The Server the Periphery connects as exists, so there is nothing
  /// to add.
  server_exists: bool,
}

impl PublicKeyValidator for OnboardingKeyValidator {
  type ValidationResult = OnboardingKey;

  /// Never called: Core is the server of every onboarding login.
  async fn validate_classical(
    &self,
    _: &SpkiPublicKey,
  ) -> anyhow::Result<()> {
    Ok(())
  }

  async fn validate(
    &self,
    public_key: HybridPublicKey,
  ) -> anyhow::Result<Self::ValidationResult> {
    let onboarding_key = db_client()
      .onboarding_keys
      .find_one(doc! { "public_key": public_key.public_key.as_str() })
      .await
      .context("Failed to query database for Server onboarding keys")?
      .context("Matching Server onboarding key not found")?;
    check_onboarding_key(
      onboarding_key,
      &public_key,
      self.server_exists,
      komodo_timestamp(),
    )
  }
}

/// Whether the Periphery which proved to hold `proved` may onboard
/// with `onboarding_key` (the one with that public key) at `now`:
/// the key wasn't used, is less than a day old, the Server doesn't
/// exist yet, and the Periphery proved the post-quantum key the
/// onboarding key was created with, if any.
///
/// That one is known from the start (it comes with the private key
/// the admin copies to the Periphery), so there is nothing to pin at
/// the first use: a key created with one requires it. One of 2.4 may
/// have none, and is its public key alone, as before.
///
/// An agent whose Server exists needs none of this: it logs in with
/// its own key ([existing_server_handler]).
///
/// A key never changes a Server which exists. Komodo 2.4 had
/// `privileged` keys which did, and a stored one is a key like any
/// other now.
fn check_onboarding_key(
  onboarding_key: OnboardingKey,
  proved: &HybridPublicKey,
  server_exists: bool,
  now: i64,
) -> anyhow::Result<OnboardingKey> {
  // First, as it is what helps: the upgrade from 2.4 switches every
  // key off, and its Peripheries may still have one.
  if server_exists {
    return Err(anyhow!(
      "This Server exists already, and an onboarding key only adds new ones: check in Komodo that the Server is enabled and has no address"
    ));
  }
  // One of 2.4 could be used any number of times, and without an
  // expiry forever: it is no more than a new one.
  if !onboarding_key.enabled
    || !onboarding_key.onboarded.is_empty()
    || onboarding_key.expires <= now
  {
    return Err(unusable_onboarding_key());
  }
  let pinned = match onboarding_key.post_quantum.as_str() {
    "" => None,
    // One which doesn't read as a fingerprint (the database edited
    // by hand) is one nothing proves: it stays required.
    fingerprint => Some(
      PqFingerprint::parse(fingerprint)
        .unwrap_or_else(|_| super::unprovable_fingerprint()),
    ),
  };
  let pin = HybridPublicKey {
    public_key: SpkiPublicKey::from(
      onboarding_key.public_key.clone(),
    ),
    post_quantum: pinned,
  };
  match pin.check(proved) {
    PinVerdict::Match | PinVerdict::MatchUnpinned => {
      Ok(onboarding_key)
    }
    PinVerdict::PostQuantumRequired => {
      Err(match &proved.post_quantum {
        None => anyhow!(
          "This onboarding key comes with a post-quantum key, which the Periphery didn't prove to hold: it takes Periphery v2.4 or later, with the onboarding key as Komodo showed it"
        ),
        Some(_) => anyhow!(
          "The Periphery proved another post-quantum key than the one this onboarding key was created with: give it the onboarding key as Komodo showed it"
        ),
      })
    }
    // Not reached: the key was looked up by the one proved.
    PinVerdict::OtherKey => {
      Err(anyhow!("Matching Server onboarding key not found"))
    }
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::time::Instant;

  use bytes::Bytes;
  use encoding::{CastBytes as _, Decode as _};
  use mogh_pki::EncodedKeyPair;
  use periphery_client::transport::{
    EncodedTransportMessage, TransportMessage,
  };
  use tokio::sync::{mpsc, oneshot};
  use tokio_util::sync::CancellationToken;
  use transport::{
    auth::{ClientLoginFlow, ConnectionIdentifiers},
    timeout::MaybeWithTimeout,
    websocket::{
      WebsocketMessage, WebsocketReceiver, WebsocketSender,
      session::{test_legacy, test_session},
    },
  };

  use komodo_client::api::write::CreateOnboardingKey;

  use super::super::tests::FakeKeys;
  use super::*;

  /// A socket recording what is sent on it (as it is: no login
  /// ran on it, so it has no session).
  #[derive(Default)]
  struct Recorder {
    sent: Vec<Bytes>,
  }

  struct Unused;

  impl WebsocketSender for Unused {
    async fn ping(&mut self) -> anyhow::Result<()> {
      unreachable!()
    }
    async fn send(&mut self, _: Bytes) -> anyhow::Result<()> {
      unreachable!()
    }
    async fn close(&mut self) -> anyhow::Result<()> {
      unreachable!()
    }
  }

  impl WebsocketReceiver for Unused {
    type CloseFrame = ();
    fn set_cancel(&mut self, _: CancellationToken) {}
    async fn recv(&mut self) -> anyhow::Result<WebsocketMessage> {
      unreachable!()
    }
  }

  impl Websocket for Recorder {
    fn split(self) -> (impl WebsocketSender, impl WebsocketReceiver) {
      (Unused, Unused)
    }

    async fn send(&mut self, bytes: Bytes) -> anyhow::Result<()> {
      self.sent.push(bytes);
      Ok(())
    }

    async fn close(&mut self) -> anyhow::Result<()> {
      Ok(())
    }

    fn recv_inner(
      &mut self,
    ) -> MaybeWithTimeout<
      impl Future<Output = anyhow::Result<WebsocketMessage>> + Send,
    > {
      MaybeWithTimeout::new(std::future::pending())
    }
  }

  /// The login message sent, as Periphery reads it.
  fn login_answer(sent: &[Bytes]) -> anyhow::Result<LoginMessage> {
    let [message] = sent else {
      panic!("expected one message, got {}", sent.len());
    };
    let TransportMessage::Login(message) =
      EncodedTransportMessage::from_vec(message.to_vec())
        .decode()
        .unwrap()
    else {
      panic!("expected a login message");
    };
    message.decode()
  }

  /// K4-8: the budget stays far above honest traffic (a Periphery
  /// refused at every retry while its new key awaits confirmation,
  /// many Peripheries behind one NAT address).
  #[test]
  fn the_login_budget_is_far_above_honest_retries() {
    assert_eq!(MAX_LOGIN_FAILURES, 300);
    assert_eq!(LOGIN_FAILURE_WINDOW, Duration::from_secs(60));
  }

  /// K4-8: only refused logins count. The checks before the upgrade
  /// and the logins which go through never do; once refused logins
  /// use up the budget, the client is refused (`429`) before the
  /// upgrade and no login of it runs, while other clients go on.
  #[tokio::test]
  async fn only_refused_logins_count_against_the_budget() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let limiter = RateLimiter::new(false, 3, LOGIN_FAILURE_WINDOW);
    let ip: IpAddr = "192.0.2.20".parse().unwrap();
    let other: IpAddr = "192.0.2.21".parse().unwrap();
    for _ in 0..10 {
      check_login_budget(&limiter, &ip).await.unwrap();
      limited_login(&limiter, &ip, async { anyhow::Ok(()) })
        .await
        .unwrap();
    }
    for _ in 0..3 {
      check_login_budget(&limiter, &ip).await.unwrap();
      let e = limited_login(&limiter, &ip, async {
        Err::<(), _>(anyhow!("Periphery public key is invalid"))
      })
      .await
      .unwrap_err();
      assert_eq!(e.status, StatusCode::UNAUTHORIZED);
      assert!(format!("{:#}", e.error).contains("is invalid"));
    }
    let e = check_login_budget(&limiter, &ip).await.unwrap_err();
    assert_eq!(e.status, StatusCode::TOO_MANY_REQUESTS);
    let ran = AtomicBool::new(false);
    let e = limited_login(&limiter, &ip, async {
      ran.store(true, Ordering::SeqCst);
      anyhow::Ok(())
    })
    .await
    .unwrap_err();
    assert_eq!(e.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(!ran.load(Ordering::SeqCst));
    check_login_budget(&limiter, &other).await.unwrap();
    limited_login(&limiter, &other, async { anyhow::Ok(()) })
      .await
      .unwrap();
  }

  /// What the onboarding login of a client ends with which sends
  /// nothing (time is paused).
  async fn login_without_a_key() -> anyhow::Result<OnboardingKey> {
    let keys = EncodedKeyPair::generate(PkiKind::Mutual).unwrap();
    ServerLoginFlow::login(LoginFlowArgs {
      socket: &mut SessionWebsocket::new(Recorder::default()),
      identifiers: ConnectionIdentifiers {
        host: b"komodo.example.com",
        query: b"server=web-1",
        accept: b"accept",
      },
      private_key: keys.private.as_str(),
      public_key_validator: OnboardingKeyValidator {
        server_exists: false,
      },
    })
    .await
  }

  /// K-A-1: a Periphery without an onboarding key, whose Server is
  /// missing, disabled or has an address, leaves the login it is
  /// offered, again and again. It tried no key, so it doesn't use up
  /// the budget of its address, as it did: every other Periphery
  /// behind it was refused. An onboarding key which is refused counts.
  #[tokio::test(start_paused = true)]
  async fn leaving_the_offer_to_onboard_is_no_refused_login() {
    let limiter = RateLimiter::new(false, 3, LOGIN_FAILURE_WINDOW);
    let ip: IpAddr = "192.0.2.22".parse().unwrap();
    for _ in 0..10 {
      check_login_budget(&limiter, &ip).await.unwrap();
      let e = limited_onboarding_login(
        &limiter,
        &ip,
        login_without_a_key(),
      )
      .await
      .unwrap_err();
      assert_eq!(e.status, StatusCode::UNAUTHORIZED);
    }
    for _ in 0..3 {
      check_login_budget(&limiter, &ip).await.unwrap();
      limited_onboarding_login(&limiter, &ip, async {
        Err::<(), _>(anyhow!("Onboarding key is invalid"))
      })
      .await
      .unwrap_err();
    }
    let e = check_login_budget(&limiter, &ip).await.unwrap_err();
    assert_eq!(e.status, StatusCode::TOO_MANY_REQUESTS);

    // The login of an existing Server counts also when the client
    // leaves it.
    let other: IpAddr = "192.0.2.23".parse().unwrap();
    for _ in 0..3 {
      check_login_budget(&limiter, &other).await.unwrap();
      limited_login(&limiter, &other, login_without_a_key())
        .await
        .unwrap_err();
    }
    let e = check_login_budget(&limiter, &other).await.unwrap_err();
    assert_eq!(e.status, StatusCode::TOO_MANY_REQUESTS);
  }

  /// K-A-1: the tries which don't count as refused logins still cost
  /// a Server lookup each: a client's tries are bounded too, far above
  /// what a Periphery before v2.4 makes which leaves at every offer.
  #[tokio::test]
  async fn the_tries_to_connect_are_bounded() {
    let limiter = RateLimiter::new(false, 3, LOGIN_FAILURE_WINDOW);
    let ip: IpAddr = "192.0.2.24".parse().unwrap();
    for _ in 0..3 {
      count_connection_try(&limiter, &ip).await.unwrap();
    }
    let e = count_connection_try(&limiter, &ip).await.unwrap_err();
    assert_eq!(e.status, StatusCode::TOO_MANY_REQUESTS);
    let other: IpAddr = "192.0.2.25".parse().unwrap();
    count_connection_try(&limiter, &other).await.unwrap();

    // Off with the login limiter.
    let off = RateLimiter::new(true, 3, LOGIN_FAILURE_WINDOW);
    for _ in 0..10 {
      count_connection_try(&off, &ip).await.unwrap();
    }

    let tries = LOGIN_FAILURE_WINDOW.as_secs()
      / ONBOARDING_OFFER_DELAY.as_secs();
    assert!(MAX_CONNECTION_TRIES >= 50 * tries as usize);
  }

  /// O-K-20: a refused login is logged with its error once, with its
  /// causes ([Refusal]). On a refusal the limiter counts, it puts the
  /// attempts left on top, which shows the error with its causes
  /// already: the whole chain (`{:#}`) showed them twice. A `429`,
  /// and a refusal it doesn't count (a client which tried no key),
  /// show their whole chain.
  #[tokio::test(start_paused = true)]
  async fn a_refusal_is_logged_once_with_its_causes() {
    let limiter = RateLimiter::new(false, 1, LOGIN_FAILURE_WINDOW);
    let ip: IpAddr = "192.0.2.28".parse().unwrap();
    let e = limited_login(&limiter, &ip, async {
      Err::<(), _>(
        anyhow!("Periphery public key is invalid")
          .context("Failed to log in"),
      )
    })
    .await
    .unwrap_err();
    assert_eq!(
      Refusal(&e.error).to_string(),
      "Failed to log in: Periphery public key is invalid | You have 0 attempts remaining"
    );

    let e = check_login_budget(&limiter, &ip).await.unwrap_err();
    assert_eq!(e.status, StatusCode::TOO_MANY_REQUESTS);
    let shown = Refusal(&e.error).to_string();
    assert!(shown.starts_with("Too many attempts"), "{shown}");
    assert_eq!(shown, format!("{:#}", e.error));

    let other: IpAddr = "192.0.2.29".parse().unwrap();
    let e = limited_onboarding_login(
      &limiter,
      &other,
      login_without_a_key(),
    )
    .await
    .unwrap_err();
    assert!(e.error.chain().count() > 1, "{:#}", e.error);
    assert_eq!(
      Refusal(&e.error).to_string(),
      format!("{:#}", e.error)
    );
  }

  /// K-A-1: the offer to onboard comes after a wait, the only one a
  /// Periphery before v2.4 without an onboarding key has between its
  /// tries, and in time for it (it gives up after 2 seconds).
  #[tokio::test(start_paused = true)]
  async fn the_offer_to_onboard_slows_a_periphery_down() {
    let mut socket = SessionWebsocket::new(Recorder::default());
    let start = tokio::time::Instant::now();
    offer_onboarding(&mut socket).await.unwrap();
    let waited = start.elapsed();
    assert!(
      waited >= Duration::from_secs(1)
        && waited < Duration::from_millis(1500),
      "{waited:?}"
    );
    assert!(matches!(
      login_answer(&socket.socket().sent).unwrap(),
      LoginMessage::OnboardingFlow(true)
    ));
  }

  /// D-K13: the host a Periphery login binds is taken from
  /// X-Forwarded-Host only when the socket peer is one of Core's
  /// `trusted_proxies`, as X-Forwarded-For is; from any other peer,
  /// from the Host header. (X-Forwarded-Proto tells only the default
  /// port, from any peer: lib/transport's tests.)
  #[tokio::test]
  async fn only_trusted_proxies_set_the_host_a_login_binds() {
    let bound_host =
      async |peer: &str, trusted_proxies: Option<TrustedProxies>| {
        let mut request = axum::http::Request::builder()
          .uri("/ws/periphery?server=web-1")
          .header("host", "komodo.example.com")
          .header("x-forwarded-host", "relay.example.net")
          .header("x-forwarded-proto", "https")
          .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
          .body(())
          .unwrap();
        request.extensions_mut().insert(ConnectInfo(
          SocketAddr::new(peer.parse().unwrap(), 50_000),
        ));
        if let Some(trusted_proxies) = trusted_proxies {
          request.extensions_mut().insert(trusted_proxies);
        }
        let (mut parts, ()) = request.into_parts();
        let ForwardedHostTrusted(trusted) =
          ForwardedHostTrusted::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        HeaderConnectionIdentifiers::extract(
          &mut parts.headers,
          false,
          trusted,
        )
        .unwrap()
        .host
      };
    let listed =
      || Some(TrustedProxies::from_config(["10.0.0.5"]).unwrap());
    // An untrusted peer: the Host header, the forwarded ones ignored.
    for (peer, policy) in [
      ("203.0.113.7", None),
      ("10.0.0.6", listed()),
      ("10.0.0.5", Some(TrustedProxies::None)),
      ("203.0.113.7", Some(TrustedProxies::private())),
    ] {
      assert_eq!(
        bound_host(peer, policy.clone()).await,
        "komodo.example.com",
        "{peer} {policy:?}"
      );
    }
    // A trusted proxy (the default trusts private peers): the
    // forwarded host, its scheme telling the default port.
    for (peer, policy) in [
      ("10.0.0.5", listed()),
      ("::ffff:10.0.0.5", listed()),
      ("172.18.0.2", None),
      ("203.0.113.7", Some(TrustedProxies::All)),
    ] {
      assert_eq!(
        bound_host(peer, policy.clone()).await,
        "relay.example.net",
        "{peer} {policy:?}"
      );
    }
    // No socket peer known: never trusted (unless every peer is).
    assert!(!peer_trusted(None, &TrustedProxies::private()));
    assert!(peer_trusted(None, &TrustedProxies::All));
  }

  /// The address of a Periphery which onboards.
  const PERIPHERY: IpAddr =
    IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 26));

  /// Keeps the messages logged at one level on the thread it is set
  /// for.
  #[derive(Clone)]
  pub(crate) struct Logged {
    level: tracing::Level,
    messages: Arc<std::sync::Mutex<Vec<String>>>,
  }

  impl Logged {
    pub(crate) fn at(level: tracing::Level) -> Logged {
      Logged {
        level,
        messages: Default::default(),
      }
    }

    /// The messages since the last call.
    pub(crate) fn take(&self) -> Vec<String> {
      std::mem::take(&mut *self.messages.lock().unwrap())
    }
  }

  impl tracing::Subscriber for Logged {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
      *metadata.level() == self.level
    }

    fn event(&self, event: &tracing::Event<'_>) {
      struct Message(String);
      impl tracing::field::Visit for Message {
        fn record_debug(
          &mut self,
          field: &tracing::field::Field,
          value: &dyn std::fmt::Debug,
        ) {
          if field.name() == "message" {
            self.0 = format!("{value:?}");
          }
        }
      }
      let mut message = Message(String::new());
      event.record(&mut message);
      self.messages.lock().unwrap().push(message.0);
    }

    fn new_span(
      &self,
      _: &tracing::span::Attributes<'_>,
    ) -> tracing::span::Id {
      tracing::span::Id::from_u64(1)
    }
    fn record(
      &self,
      _: &tracing::span::Id,
      _: &tracing::span::Record<'_>,
    ) {
    }
    fn record_follows_from(
      &self,
      _: &tracing::span::Id,
      _: &tracing::span::Id,
    ) {
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
  }

  /// A Periphery before v2.4 sends the key of the Server without a
  /// session, which is warned about.
  #[tokio::test]
  async fn a_key_sent_without_a_session_is_warned_about() {
    let warnings = Logged::at(tracing::Level::WARN);
    let _logged = tracing::subscriber::set_default(warnings.clone());
    let before_2_4 = test_legacy(Recorder::default());
    warn_onboarding_without_session(&before_2_4, &PERIPHERY, "web-1");
    let [warning] = warnings.take().try_into().unwrap();
    assert!(
      warning.contains("192.0.2.26 onboarding as Server web-1 runs a version before v2.4"),
      "{warning}"
    );
    let in_session = test_session(Recorder::default());
    warn_onboarding_without_session(&in_session, &PERIPHERY, "web-1");
    assert_eq!(warnings.take(), [""; 0]);
  }

  /// The fingerprint of a post-quantum key (of no real one: 32
  /// times `byte`).
  fn fp(byte: u8) -> String {
    data_encoding::BASE64.encode(&[byte; 32])
  }

  /// The public key a Periphery sends after its onboarding login is
  /// stored only when it is one: an X25519 public key, alone or with
  /// the fingerprint of its post-quantum key.
  #[test]
  fn the_public_key_a_periphery_onboards_with_is_checked() {
    let mutual = PkiKind::Mutual;
    let pair = mogh_pki::EncodedKeyPair::generate(mutual).unwrap();
    let hybrid = pair.hybrid_public_key(mutual).unwrap();
    assert!(hybrid.is_post_quantum());
    // As a Periphery from v2.4 on sends it, and one before.
    assert_eq!(
      server_public_key(&hybrid.to_string()).unwrap(),
      hybrid.to_string()
    );
    assert_eq!(
      server_public_key(pair.public()).unwrap(),
      pair.public()
    );
    let signature_key =
      mogh_pki::EncodedKeyPair::generate(PkiKind::Signature).unwrap();
    for no_key in [
      String::new(),
      String::from("new-key"),
      format!("{}.short", pair.public()),
      format!("{}.{}", pair.public(), fp(0).replace('A', "*")),
      signature_key.public().to_string(),
    ] {
      let e = server_public_key(&no_key).unwrap_err();
      assert!(
        format!("{e:#}").contains("which is no X25519 public key"),
        "{no_key}: {e:#}"
      );
    }
  }

  /// An onboarding key created with a post-quantum key (one Komodo
  /// generates, a chosen key which carries one) is held to it: the
  /// Periphery has to prove both. One without is its X25519 key
  /// alone. The checks from before come first.
  #[test]
  fn an_onboarding_key_is_held_to_its_post_quantum_key() {
    let (key_fp, other_fp) = (fp(1), fp(2));
    let now = 1_000_000;
    let onboarding_key = |post_quantum: &str| OnboardingKey {
      public_key: String::from("onboarding"),
      post_quantum: post_quantum.to_string(),
      enabled: true,
      expires: now + 1,
      ..Default::default()
    };
    let proved = |post_quantum: Option<&str>| HybridPublicKey {
      public_key: SpkiPublicKey::from(String::from("onboarding")),
      post_quantum: post_quantum
        .map(|fp| PqFingerprint::parse(fp).unwrap()),
    };
    let check = |key: OnboardingKey, post_quantum: Option<&str>| {
      check_onboarding_key(key, &proved(post_quantum), false, now)
        .map(|key| key.public_key)
        .map_err(|e| format!("{e:#}"))
    };
    let ok = Ok(String::from("onboarding"));
    // Created with one.
    assert_eq!(check(onboarding_key(&key_fp), Some(&key_fp)), ok);
    let none = check(onboarding_key(&key_fp), None).unwrap_err();
    assert!(none.contains("Periphery v2.4 or later"), "{none}");
    let another =
      check(onboarding_key(&key_fp), Some(&other_fp)).unwrap_err();
    assert!(
      another.contains("another post-quantum key"),
      "{another}"
    );
    // Created without one: the X25519 key alone, whatever else the
    // Periphery proves.
    assert_eq!(check(onboarding_key(""), None), ok);
    assert_eq!(check(onboarding_key(""), Some(&key_fp)), ok);
    // What reads as no fingerprint is one nothing proves.
    for post_quantum in [None, Some(key_fp.as_str())] {
      assert!(
        check(onboarding_key("garbage"), post_quantum).is_err()
      );
    }

    // Disabled, expired, or for a Server which exists: refused, also
    // with both keys proved.
    let both = proved(Some(&key_fp));
    let refused = |key: OnboardingKey, server_exists: bool| {
      check_onboarding_key(key, &both, server_exists, now)
        .unwrap_err()
        .to_string()
    };
    // As Komodo 2.4 stored them: `privileged` ones could change a
    // Server, and one without an expiry (0) worked forever.
    let of_2_4 = |expires: i64| {
      database::bson::from_document::<OnboardingKey>(doc! {
        "public_key": "onboarding",
        "post_quantum": &key_fp,
        "name": "",
        "enabled": true,
        "onboarded": [],
        "created_at": 0_i64,
        "expires": expires,
        "privileged": true,
        "tags": ["tag"],
        "copy_server": "web-1",
        "create_builder": true,
      })
      .unwrap()
    };
    let disabled = OnboardingKey {
      enabled: false,
      ..onboarding_key(&key_fp)
    };
    let expired = OnboardingKey {
      expires: now,
      ..onboarding_key(&key_fp)
    };
    let used = OnboardingKey {
      onboarded: vec![String::from("web-0")],
      ..onboarding_key(&key_fp)
    };
    for key in [disabled.clone(), expired, used, of_2_4(0)] {
      let e = refused(key, false);
      assert!(e.contains("works once, for a day"), "{e}");
    }
    let privileged = of_2_4(now + 1);
    assert!(
      check_onboarding_key(privileged.clone(), &both, false, now)
        .is_ok()
    );
    for key in [onboarding_key(&key_fp), privileged, disabled] {
      let exists = refused(key, true);
      assert!(exists.contains("only adds new ones"), "{exists}");
    }
  }

  // ==============================
  //  LOGINS AS AN EXISTING SERVER
  // ==============================

  /// Holds the `at`th message a socket sends: `reached` is told when
  /// it gets there, and the message goes out once `open` is.
  struct Gate {
    at: usize,
    reached: oneshot::Sender<()>,
    open: oneshot::Receiver<()>,
  }

  /// One end of a websocket in memory, see [socket_pair].
  struct MemorySocket {
    tx: mpsc::UnboundedSender<Bytes>,
    rx: mpsc::UnboundedReceiver<Bytes>,
    sent: usize,
    gate: Option<Gate>,
  }

  impl Websocket for MemorySocket {
    fn split(self) -> (impl WebsocketSender, impl WebsocketReceiver) {
      (Unused, Unused)
    }

    async fn send(&mut self, bytes: Bytes) -> anyhow::Result<()> {
      self.sent += 1;
      let sent = self.sent;
      if let Some(gate) = self.gate.take_if(|gate| gate.at == sent) {
        let _ = gate.reached.send(());
        let _ = gate.open.await;
      }
      self.tx.send(bytes).map_err(|_| anyhow!("Peer is gone"))
    }

    async fn close(&mut self) -> anyhow::Result<()> {
      Ok(())
    }

    fn recv_inner(
      &mut self,
    ) -> MaybeWithTimeout<
      impl Future<Output = anyhow::Result<WebsocketMessage>> + Send,
    > {
      MaybeWithTimeout::new(async {
        Ok(match self.rx.recv().await {
          Some(bytes) => WebsocketMessage::Message(
            EncodedTransportMessage::from_vec(bytes.to_vec()),
          ),
          None => WebsocketMessage::Closed,
        })
      })
    }
  }

  /// The Periphery's end and Core's end of a websocket in memory. The
  /// Periphery's end holds the message of `gate`, if any. An end
  /// which is dropped closes the socket.
  fn socket_pair(
    gate: Option<Gate>,
  ) -> (
    SessionWebsocket<MemorySocket>,
    SessionWebsocket<MemorySocket>,
  ) {
    let (to_core, from_periphery) = mpsc::unbounded_channel();
    let (to_periphery, from_core) = mpsc::unbounded_channel();
    let end = |tx, rx, gate| {
      SessionWebsocket::new(MemorySocket {
        tx,
        rx,
        sent: 0,
        gate,
      })
    };
    (
      end(to_core, from_core, gate),
      end(to_periphery, from_periphery, None),
    )
  }

  /// What Core reads off the upgrade request of a Periphery which
  /// connects to it at `komodo.example.com`.
  fn upgrade_identifiers() -> HeaderConnectionIdentifiers {
    let mut headers = HeaderMap::new();
    headers.insert("host", "komodo.example.com".parse().unwrap());
    headers.insert(
      "sec-websocket-key",
      "dGhlIHNhbXBsZSBub25jZQ==".parse().unwrap(),
    );
    HeaderConnectionIdentifiers::extract(&mut headers, false, false)
      .unwrap()
  }

  fn generated() -> EncodedKeyPair {
    EncodedKeyPair::generate(PkiKind::Mutual).unwrap()
  }

  /// An inbound Server (enabled, without an address) whose Periphery
  /// has `key`.
  fn inbound_server(id: &str, key: &EncodedKeyPair) -> Server {
    let mut server = Server {
      id: id.to_string(),
      name: id.to_string(),
      ..Default::default()
    };
    server.config.enabled = true;
    server.info.public_key = key.public.to_string();
    server
  }

  /// The side of Periphery in the logins here: it accepts any key
  /// of Core.
  struct AnyCore;

  impl PublicKeyValidator for AnyCore {
    type ValidationResult = ();

    async fn validate_classical(
      &self,
      _: &SpkiPublicKey,
    ) -> anyhow::Result<()> {
      Ok(())
    }

    async fn validate(
      &self,
      _: HybridPublicKey,
    ) -> anyhow::Result<()> {
      Ok(())
    }
  }

  /// What a Periphery which connects to Core as `server` does on its
  /// end of the socket: it takes Core's answer to the connection (no
  /// offer to onboard), logs in with `key`, and, refused, with its
  /// `onboarding` key, as Periphery 2.4 does. Without one it leaves,
  /// which closes the socket.
  async fn periphery_logs_in(
    mut socket: SessionWebsocket<MemorySocket>,
    server: &str,
    key: &EncodedKeyPair,
    onboarding: Option<&EncodedKeyPair>,
  ) -> anyhow::Result<()> {
    if socket.recv_login_onboarding_flow().await? {
      return Err(anyhow!("Core offered to onboard"));
    }
    let identifiers = upgrade_identifiers();
    let query = format!("server={server}");
    let login =
      async |socket: &mut SessionWebsocket<MemorySocket>,
             key: &EncodedKeyPair| {
        ClientLoginFlow::login_leaving_open(LoginFlowArgs {
          socket,
          identifiers: ConnectionIdentifiers {
            host: identifiers.host.as_bytes(),
            query: query.as_bytes(),
            accept: identifiers.accept.as_bytes(),
          },
          private_key: key.private.as_str(),
          public_key_validator: AnyCore,
        })
        .await
      };
    let Err(refused) = login(&mut socket, key).await else {
      return Ok(());
    };
    let Some(onboarding) = onboarding else {
      return Err(refused);
    };
    login(&mut socket, onboarding)
      .await
      .map_err(|e| anyhow!("{refused:#} | {e:#}"))
  }

  /// The side of Core in the login of a Periphery from `ip` as
  /// `server`, whose keys are in `keys`.
  async fn existing_server_login(
    socket: &mut SessionWebsocket<MemorySocket>,
    core: &EncodedKeyPair,
    keys: &(impl LoginKeyStore + Sync),
    server: &Server,
    ip: IpAddr,
  ) -> Option<(
    Arc<PeripheryConnection>,
    BufferedReceiver<EncodedTransportMessage>,
  )> {
    ExistingServerLogin {
      private_key: core.private.as_str(),
      limiter: &RateLimiter::new(
        false,
        MAX_LOGIN_FAILURES,
        LOGIN_FAILURE_WINDOW,
      ),
      keys,
    }
    .run(socket, server, &server.name, &upgrade_identifiers(), &ip)
    .await
  }

  /// The error a Server shows of its connection, with its causes.
  async fn shown_error(
    connection: &PeripheryConnection,
  ) -> Option<String> {
    connection.error().await.map(|e| {
      std::iter::once(e.error)
        .chain(e.trace)
        .collect::<Vec<_>>()
        .join(": ")
    })
  }

  /// The address of a client which tries to log in as a Server
  /// without its key.
  const ANOTHER_CLIENT: IpAddr =
    IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 27));

  /// O-K-1: whoever knows the name of a Server can start a login of
  /// it. Such a try, while the Periphery of the Server logs in,
  /// changes neither that login nor the Server's connection unless it
  /// goes through. It ended that login: the connection of a try took
  /// the place of the Server's before any key was checked.
  #[tokio::test]
  async fn a_try_without_the_key_leaves_a_login_in_progress() {
    let (core, periphery, other) =
      (generated(), generated(), generated());
    let server = inbound_server("o-k-1-in-progress", &periphery);
    let keys = FakeKeys::of(server.info.clone());
    let connections = periphery_connections();
    // The Server's connection: its Periphery restarts.
    let (current, _receiver) = connections
      .insert(
        server.id.clone(),
        PeripheryConnectionArgs::from_server(&server),
      )
      .await;
    let is_current = async |connection: &Arc<PeripheryConnection>| {
      connections
        .get(&server.id)
        .await
        .is_some_and(|current| Arc::ptr_eq(&current, connection))
    };

    // The Periphery logs in again. Its last handshake message waits
    // while the other clients try (Core waits 2 seconds for it).
    let (reached, held) = oneshot::channel();
    let (open, gate) = oneshot::channel();
    let (periphery_end, mut core_end) = socket_pair(Some(Gate {
      at: 3,
      reached,
      open: gate,
    }));
    let tries = async {
      held.await.unwrap();
      // A client which leaves before it sends a key, and one which
      // logs in with a key of its own. Only that one says something
      // about the Server: why its key is refused, as a Periphery
      // with the wrong key would.
      for (key, shown) in
        [(None, None), (Some(&other), Some("is invalid"))]
      {
        let (client, mut core_end) = socket_pair(None);
        let client = async {
          match key {
            Some(key) => {
              periphery_logs_in(client, &server.name, key, None)
                .await
                .unwrap_err();
            }
            None => {
              let mut client = client;
              client.recv_login_onboarding_flow().await.unwrap();
            }
          }
        };
        let (logged_in, ()) = tokio::join!(
          existing_server_login(
            &mut core_end,
            &core,
            &keys,
            &server,
            ANOTHER_CLIENT
          ),
          client
        );
        assert!(logged_in.is_none());
        assert!(is_current(&current).await);
        assert!(!current.cancel.is_cancelled());
        let error = shown_error(&current).await;
        match shown {
          Some(shown) => assert!(
            error.as_deref().is_some_and(|e| e.contains(shown)),
            "{error:?}"
          ),
          None => assert_eq!(error, None),
        }
      }
      open.send(()).unwrap();
    };
    let (logged_in, periphery_login, ()) = tokio::join!(
      existing_server_login(
        &mut core_end,
        &core,
        &keys,
        &server,
        PERIPHERY
      ),
      periphery_logs_in(
        periphery_end,
        &server.name,
        &periphery,
        None
      ),
      tries,
    );
    periphery_login.unwrap();
    let (connection, _receiver) =
      logged_in.expect("the login of the Periphery was ended");
    assert!(!connection.cancel.is_cancelled());
    assert!(is_current(&connection).await);
    // It took the place of the Server's connection.
    assert!(current.cancel.is_cancelled());
    assert_eq!(keys.logged_in().len(), 1);
    assert_eq!(keys.attempted().len(), 1);
  }

  /// The onboarding keys of a database from 2.4 are all switched off,
  /// and an agent keeps the one it was added with. It has its own key,
  /// and no onboarding key matters for a Server which exists.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn an_agent_with_a_disabled_onboarding_key_still_connects() {
    let db =
      crate::state::init_test_db_client("disabled_onboarding_key")
        .await;
    let core = generated();
    let now = komodo_timestamp();
    let unused = OnboardingKey {
      enabled: true,
      expires: now + 60_000,
      ..Default::default()
    };
    let disabled = OnboardingKey {
      enabled: false,
      ..unused.clone()
    };
    let used = OnboardingKey {
      onboarded: vec![String::from("web-0")],
      ..disabled.clone()
    };
    let expired = OnboardingKey {
      expires: now - 1,
      ..unused
    };
    for (name, key) in
      [("disabled", disabled), ("used", used), ("expired", expired)]
    {
      let (periphery, onboarding) = (generated(), generated());
      let stored = OnboardingKey {
        public_key: onboarding.public.to_string(),
        ..key
      };
      db.onboarding_keys.insert_one(&stored).await.unwrap();
      let id = ObjectId::new().to_hex();
      let mut server = inbound_server(&id, &periphery);
      server.name = name.to_string();
      db.servers.insert_one(&server).await.unwrap();
      let (periphery_end, mut core_end) = socket_pair(None);
      let (logged_in, periphery_login) = tokio::join!(
        existing_server_login(
          &mut core_end,
          &core,
          &ServerKeys,
          &server,
          PERIPHERY
        ),
        periphery_logs_in(
          periphery_end,
          &server.name,
          &periphery,
          Some(&onboarding)
        ),
      );
      periphery_login.unwrap_or_else(|e| panic!("{name}: {e:#}"));
      assert!(logged_in.is_some(), "{name}");
      // The key is as it was.
      let after = db
        .onboarding_keys
        .find_one(doc! { "public_key": &stored.public_key })
        .await
        .unwrap()
        .unwrap();
      assert_eq!(after.enabled, stored.enabled, "{name}");
      assert_eq!(after.onboarded, stored.onboarded, "{name}");
    }
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn an_onboarding_key_works_once_and_expires_after_a_day() {
    crate::encryption::init_test_keys();
    let db =
      crate::state::init_test_db_client("onboarding_key_once").await;
    let args = WriteArgs {
      user: system_user().to_owned(),
    };
    let before = komodo_timestamp();
    let created = CreateOnboardingKey {
      name: String::from("rack 1"),
    }
    .resolve(&args)
    .await
    .map_err(|e| e.error)
    .unwrap();
    let key = created.created;
    // What the agent has proves the key which is stored.
    let proved = EncodedKeyPair::from_private_key(
      PkiKind::Mutual,
      &created.private_key,
    )
    .unwrap()
    .hybrid_public_key(PkiKind::Mutual)
    .unwrap();
    assert_eq!(proved.public_key.as_str(), key.public_key);

    let day = 24 * 60 * 60 * 1000;
    assert!(key.expires >= before + day);
    assert!(key.expires <= komodo_timestamp() + day);
    let at = |now: i64| {
      check_onboarding_key(key.clone(), &proved, false, now)
    };
    at(key.expires - 1).unwrap();
    let e = at(key.expires).unwrap_err();
    assert!(e.to_string().contains("for a day"), "{e}");

    // A name no Server can have: the key isn't used up by that.
    let new_key = || generated().public.to_string();
    let validate = || {
      OnboardingKeyValidator {
        server_exists: false,
      }
      .validate(proved.clone())
    };
    let bad_name = ObjectId::new().to_hex();
    add_onboarded_server(&key, bad_name, new_key())
      .await
      .unwrap_err();
    let key = validate().await.unwrap();
    let switch_on = async || {
      let on = doc! { "$set": { "enabled": true } };
      let this = doc! { "public_key": &key.public_key };
      db.onboarding_keys.update_one(this, on).await.unwrap();
    };
    // It is once the Server is stored, though its creation fails
    // after that: here as no Update can be written.
    let updates = async |validator: database::bson::Document| {
      let change =
        doc! { "collMod": "Update", "validator": validator };
      db.db.run_command(change).await.unwrap();
    };
    db.db.run_command(doc! { "create": "Update" }).await.ok();
    updates(doc! { "never": { "$exists": true } }).await;
    add_onboarded_server(&key, "stored".into(), new_key())
      .await
      .unwrap_err();
    updates(doc! {}).await;
    let stored = doc! { "name": "stored" };
    db.servers.find_one(stored.clone()).await.unwrap().unwrap();
    validate().await.unwrap_err();
    switch_on().await;
    // Not when another Server has the agent's key, or the name:
    // nothing was created.
    let taken_key = generated().public;
    db.servers
      .update_one(
        stored,
        doc! { "$set": {
          "info.public_key": taken_key.as_str(),
        } },
      )
      .await
      .unwrap();
    for (name, agent_key) in
      [("web", taken_key.to_string()), ("stored", new_key())]
    {
      let e = add_onboarded_server(&key, name.into(), agent_key)
        .await
        .unwrap_err();
      assert!(!e.to_string().contains("works once"), "{name}: {e}");
      validate().await.unwrap();
    }
    assert_eq!(db.servers.count_documents(doc! {}).await.unwrap(), 1);

    // Two agents logged in with it at the same time.
    let (one, two) = tokio::join!(
      add_onboarded_server(&key, "web-1".into(), new_key()),
      add_onboarded_server(&key, "web-2".into(), new_key()),
    );
    let (added, refused) = match (one, two) {
      (Ok(()), Err(e)) => ("web-1", e),
      (Err(e), Ok(())) => ("web-2", e),
      both => panic!("{both:?}"),
    };
    assert!(refused.to_string().contains("works once"), "{refused}");
    let server = db
      .servers
      .find_one(doc! { "name": added })
      .await
      .unwrap()
      .unwrap();
    assert!(server.config.enabled);
    assert_eq!(db.servers.count_documents(doc! {}).await.unwrap(), 2);
    let used = db
      .onboarding_keys
      .find_one(doc! { "public_key": &key.public_key })
      .await
      .unwrap()
      .unwrap();
    assert!(!used.enabled);
    assert_eq!(used.onboarded, [server.id]);

    // From now on its login is refused.
    let e = validate().await.unwrap_err();
    assert!(e.to_string().contains("works once"), "{e}");
  }

  /// O-K-1: a login which went through takes the place of the
  /// Server's connection, as before: also of one which still counts
  /// as connected (its Periphery is gone, which Core notices within
  /// 10 seconds). It keeps what outlives a connection (the error, the
  /// open requests), and the key it logged in with tells it is the
  /// Server's: a request to the Server leaves it in place.
  #[tokio::test]
  async fn a_login_which_went_through_takes_over() {
    let (core, periphery) = (generated(), generated());
    let server = inbound_server("o-k-1-takes-over", &periphery);
    let keys = FakeKeys::of(server.info.clone());
    let connections = periphery_connections();
    for connected in [false, true] {
      let (old, _receiver) = connections
        .insert(
          server.id.clone(),
          PeripheryConnectionArgs::from_server(&server),
        )
        .await;
      old.set_connected(connected);
      let (periphery_end, mut core_end) = socket_pair(None);
      let (logged_in, periphery_login) = tokio::join!(
        existing_server_login(
          &mut core_end,
          &core,
          &keys,
          &server,
          PERIPHERY
        ),
        periphery_logs_in(
          periphery_end,
          &server.name,
          &periphery,
          None
        ),
      );
      periphery_login.unwrap();
      let (connection, _receiver) = logged_in.unwrap();
      assert!(Arc::ptr_eq(
        &connections.get(&server.id).await.unwrap(),
        &connection
      ));
      assert!(old.cancel.is_cancelled(), "{connected}");
      assert!(!connection.cancel.is_cancelled());
      assert!(Arc::ptr_eq(&old.error, &connection.error));
      assert!(Arc::ptr_eq(&old.responses, &connection.responses));
      assert_eq!(
        connection.proved_key().as_ref(),
        keys.logged_in().last()
      );
      let saved = Server {
        info: keys.info(),
        ..server.clone()
      };
      assert!(
        connection
          .serves(PeripheryConnectionArgs::from_server(&saved))
      );
    }
  }

  /// O-K-1: a Server deleted while its Periphery logs in lost its
  /// connection before the login took its place, and a connection
  /// of a deleted Server is ended by nothing: the login is dropped.
  #[tokio::test]
  async fn a_login_of_a_server_deleted_meanwhile_is_dropped() {
    let (core, periphery) = (generated(), generated());
    let server = inbound_server("o-k-1-deleted", &periphery);
    let keys = FakeKeys::of(server.info.clone());
    keys
      .deleted_at_login
      .store(true, std::sync::atomic::Ordering::SeqCst);
    let (periphery_end, mut core_end) = socket_pair(None);
    let (logged_in, periphery_login) = tokio::join!(
      existing_server_login(
        &mut core_end,
        &core,
        &keys,
        &server,
        PERIPHERY
      ),
      periphery_logs_in(
        periphery_end,
        &server.name,
        &periphery,
        None
      ),
    );
    // Periphery was let in, and finds the socket closed.
    periphery_login.unwrap();
    assert!(logged_in.is_none());
    assert!(periphery_connections().get(&server.id).await.is_none());
  }

  /// O-K-1: why a login was refused stays on the Server as the error
  /// of its connection, which the Server shows, also when it has no
  /// connection. Not on a connected one: that error is about the
  /// connection.
  #[tokio::test]
  async fn a_refused_login_leaves_why_on_a_server_not_connected() {
    let connections = periphery_connections();
    let server = Server {
      id: String::from("o-k-1-refused"),
      ..Default::default()
    };
    let args = PeripheryConnectionArgs::from_server(&server);
    connections.set_login_error(args, anyhow!("refused")).await;
    let connection = connections.get(&server.id).await.unwrap();
    assert!(!connection.connected());
    assert_eq!(
      shown_error(&connection).await.as_deref(),
      Some("refused")
    );
    connection.set_connected(true);
    connection.clear_error().await;
    connections.set_login_error(args, anyhow!("again")).await;
    assert_eq!(shown_error(&connection).await, None);
  }

  /// O-K-3: a refused login of a Periphery is logged with why its key
  /// was refused, also when it then tries an onboarding key (as
  /// Periphery 2.4 does, which Core no longer takes there).
  #[tokio::test]
  async fn a_refused_login_is_logged_with_why_its_key_was_refused() {
    let logged = Logged::at(tracing::Level::DEBUG);
    let _logged = tracing::subscriber::set_default(logged.clone());
    let (core, periphery, other, onboarding) =
      (generated(), generated(), generated(), generated());
    let server = inbound_server("o-k-3-refused", &periphery);
    let keys = FakeKeys::of(server.info.clone());
    let refused_login =
      async |onboarding: Option<&EncodedKeyPair>| {
        let (client, mut core_end) = socket_pair(None);
        let (logged_in, refused) = tokio::join!(
          existing_server_login(
            &mut core_end,
            &core,
            &keys,
            &server,
            ANOTHER_CLIENT
          ),
          periphery_logs_in(client, &server.name, &other, onboarding),
        );
        assert!(logged_in.is_none());
        refused.unwrap_err();
      };
    // Other tests reach the same log lines on their own threads. One
    // which reaches a line first while this subscriber is being set
    // can leave the line off for every subscriber. So the lines are
    // reached once, and then whether each is on is worked out again,
    // with this subscriber.
    refused_login(None).await;
    tracing::callsite::rebuild_interest_cache();
    logged.take();
    for onboarding in [None, Some(&onboarding)] {
      refused_login(onboarding).await;
      let messages = logged.take();
      let refusals = messages
        .iter()
        .filter(|message| {
          message.starts_with(
            "Refused Periphery login from 192.0.2.27 as Server o-k-3-refused | ",
          )
        })
        .collect::<Vec<_>>();
      let [refusal] = refusals.as_slice() else {
        panic!("{messages:#?}");
      };
      assert!(
        refusal.contains(
          "Ensure public key matches configured Periphery Public Key"
        ) && refusal.contains("is invalid"),
        "{refusal}"
      );
      assert!(!refusal.contains("handshake_m1"), "{refusal}");
      // O-K-20: once, followed by the attempts left.
      assert_eq!(
        refusal.matches("is invalid").count(),
        1,
        "{refusal}"
      );
      assert!(
        refusal.ends_with(" | You have 299 attempts remaining"),
        "{refusal}"
      );
      assert!(
        !messages
          .iter()
          .any(|message| message.contains("failed to onboard")),
        "{messages:#?}"
      );
    }
  }

  /// O-K-1c: a try to log in as a Server makes no request to the
  /// Server wait, while it is under way or once it was refused,
  /// whatever it sent: whoever knows the name of a Server can start
  /// one. Requests wait only for the login Core expects, where it
  /// ended a connection the Server's keys no longer accept
  /// ([super::PeripheryConnections::remove_stale]).
  #[tokio::test]
  async fn a_try_without_the_key_makes_no_request_wait() {
    let (core, periphery, other) =
      (generated(), generated(), generated());
    let server = inbound_server("o-k-1c-untrusted", &periphery);
    let keys = FakeKeys::of(server.info.clone());
    // A request to the Server, which goes on or fails at once.
    let request = async || {
      let started = Instant::now();
      let client = crate::periphery::PeripheryClient::new(
        PeripheryConnectionArgs::from_server(&server),
      )
      .await;
      let waited = started.elapsed();
      assert!(waited < Duration::from_millis(100), "{waited:?}");
      assert_eq!(
        periphery_connections().relogin_deadline(&server.id),
        None
      );
      client
    };
    // A client which sends no key, and one which logs in with a key
    // of its own.
    for key in [None, Some(&other)] {
      // The try is held while it waits for the client: for the last
      // message of its handshake (Core waits 2 seconds for it), or
      // for a key, which one leaving without sending any never sends.
      let (reached, held) = oneshot::channel();
      let (open, gate) = oneshot::channel();
      let (gate, hold) = match key {
        Some(_) => (
          Some(Gate {
            at: 3,
            reached,
            open: gate,
          }),
          None,
        ),
        None => (None, Some((reached, gate))),
      };
      let (client, mut core_end) = socket_pair(gate);
      let client = async {
        match key {
          Some(key) => {
            periphery_logs_in(client, &server.name, key, None)
              .await
              .unwrap_err();
          }
          None => {
            let mut client = client;
            client.recv_login_onboarding_flow().await.unwrap();
            let (reached, open) = hold.unwrap();
            reached.send(()).unwrap();
            let _ = open.await;
          }
        }
      };
      let during = async {
        held.await.unwrap();
        // The try runs on its own connection: the Server has none.
        let client = request().await;
        open.send(()).unwrap();
        client
      };
      let (logged_in, (), during) = tokio::join!(
        existing_server_login(
          &mut core_end,
          &core,
          &keys,
          &server,
          ANOTHER_CLIENT
        ),
        client,
        during,
      );
      assert!(logged_in.is_none());
      assert!(during.is_err());
      // Refused: a request fails without a connection, or goes out on
      // the one the refused key login left to show why
      // ([super::PeripheryConnections::set_login_error]).
      assert_eq!(request().await.is_ok(), key.is_some());
    }
    periphery_connections().remove(&server.id).await;
  }
}
