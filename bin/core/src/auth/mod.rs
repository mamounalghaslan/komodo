//! Logging in: one admin, with a username and password, and a second
//! factor. Which account that is, on a database from before v3 with
//! several, is decided in [accounts].

use std::{
  net::IpAddr,
  str::FromStr,
  sync::{Arc, LazyLock},
  time::Duration,
};

use anyhow::{Context as _, anyhow};
use async_timing_util::{Timelength, get_timelength_in_ms};
use database::{
  bson::{doc, oid::ObjectId},
  mungos::by_id::update_one_by_id,
};
use mogh_auth_client::api::manage::CreateApiKey;
use mogh_auth_server::{
  AuthImpl, CredentialChange, DynFuture, Login,
  RequestAuthentication,
  api_key::StoredApiKey,
  passkey::Passkey,
  provider::{jwt::JwtProvider, passkey::PasskeyProvider},
  rand::random_string,
  user::BoxAuthUser,
};
use mogh_error::{AddStatusCode, AddStatusCodeError, StatusCode};
use mogh_rate_limit::RateLimiter;
use tegu_client::entities::{
  tegu_timestamp,
  user::{NewUserParams, User, UserConfig, admin_service_user},
};

use crate::{
  config::core_config,
  encryption::{
    self, USER_PASSKEY, USER_TOTP_RECOVERY_CODES, USER_TOTP_SECRET,
  },
  helpers::{
    query::get_user, status::is_duplicate_key_error,
    validations::validate_password,
  },
  state::db_client,
};

#[cfg(test)]
mod login_tests;
mod user;

pub mod accounts;
pub mod audit;
pub mod session;

pub use user::AuthUser;

use accounts::{LogIn, Unreadable};
use session::Session;

/// The example `jwt_secret` of the `compose.env` bundled before v2.4.
const EXAMPLE_JWT_SECRET: &str = "a_random_jwt_secret";

/// The provider of the app tokens, built from `jwt_secret` with
/// `JwtProvider::try_new`: a configured secret under 32 bytes is
/// refused, and Core doesn't start ([check_jwt_provider]). Anyone who
/// knows the secret, or guesses it offline from any token they got,
/// can issue tokens for any user.
static JWT_PROVIDER: LazyLock<anyhow::Result<JwtProvider>> =
  LazyLock::new(|| {
    let config = core_config();
    let ttl_ms = get_timelength_in_ms(
      config.jwt_ttl.to_string().parse().unwrap_or_else(|e| {
        warn!(
          "Failed to parse 'jwt_ttl' | Using default of 1-day | {e:?}"
        );
        Timelength::OneDay
      }),
    );
    jwt_provider(&config.jwt_secret, ttl_ms)
  });

/// The refusal of a configured `jwt_secret` under 32 bytes, which
/// stops Core at startup like other bad config: called before anything
/// issues or checks a token.
pub fn check_jwt_provider() -> anyhow::Result<()> {
  match JWT_PROVIDER.as_ref() {
    Ok(_) => Ok(()),
    // The error names the minimum and the length, never the secret.
    Err(e) => Err(anyhow!("{e:#}")),
  }
}

fn jwt_provider(
  configured: &str,
  ttl_ms: u128,
) -> anyhow::Result<JwtProvider> {
  let secret = if configured.is_empty() {
    // Logins don't survive a restart, as documented.
    random_string(40)
  } else if configured == EXAMPLE_JWT_SECRET {
    error!(
      "'jwt_secret' (TEGU_JWT_SECRET) is the example value \
      from the example compose.env, which anyone can issue tokens with. It \
      is not used: Core uses a random secret instead, so logins \
      don't survive a restart. Set it \
      to a random secret of at least 32 bytes, eg. \
      'openssl rand -hex 32'."
    );
    random_string(40)
  } else {
    configured.to_string()
  };
  // Fixed app-specific iss / aud claims. Logins from before an
  // upgrade from 2.4 (issued by "Komodo") don't count anymore:
  // everyone logs in once more.
  Ok(
    JwtProvider::try_new(secret.as_bytes(), ttl_ms)?
      .with_iss(APP_NAME)
      .with_aud(APP_NAME),
  )
}

/// The startup check of the settings the general and the local login
/// limiters are built from ([GENERAL_RATE_LIMITER],
/// [LOCAL_LOGIN_RATE_LIMITER]). With `auth_rate_limit_disabled` the
/// limiters are off, and the other two settings count for nothing.
/// Else:
///
/// - Zero `auth_rate_limit_max_attempts` refuses every authentication
///   attempt, locking the instance out: an `Err`, which stops Core (in
///   2.3 the same setting refused every login, so no working install
///   has it).
/// - A zero `auth_rate_limit_window_seconds` forgets every failure at
///   once: the limiters are off in effect, while the config says they
///   are on. The warning, logged once at startup. Core still starts,
///   as it did with it before.
pub fn check_auth_rate_limit(
  disabled: bool,
  max_attempts: u16,
  window_seconds: u64,
) -> anyhow::Result<Option<&'static str>> {
  if disabled {
    return Ok(None);
  }
  if max_attempts < 1 {
    return Err(anyhow!(
      "must be at least 1 (use 'auth_rate_limit_disabled' to turn \
      the limiter off)"
    ));
  }
  if window_seconds < 1 {
    return Ok(Some(
      "The auth rate limiter is off in effect: \
      'auth_rate_limit_window_seconds' \
      (TEGU_AUTH_RATE_LIMIT_WINDOW_SECONDS) is 0, which forgets \
      every failed attempt at once, so passwords and 2fa codes \
      can be guessed without a limit. Set a window of at \
      least 1 second to limit them, or 'auth_rate_limit_disabled' \
      (TEGU_AUTH_RATE_LIMIT_DISABLED) to turn the limiter off on \
      purpose.",
    ));
  }
  Ok(None)
}

pub static GENERAL_RATE_LIMITER: LazyLock<Arc<RateLimiter>> =
  LazyLock::new(|| {
    let config = core_config();
    RateLimiter::new(
      config.auth_rate_limit_disabled,
      config.auth_rate_limit_max_attempts as usize,
      Duration::from_secs(config.auth_rate_limit_window_seconds),
    )
  });

static LOCAL_LOGIN_RATE_LIMITER: LazyLock<Arc<RateLimiter>> =
  LazyLock::new(|| {
    let config = core_config();
    RateLimiter::new(
      config.auth_rate_limit_disabled,
      config.auth_rate_limit_max_attempts as usize,
      Duration::from_secs(config.auth_rate_limit_window_seconds),
    )
  });

/// Authenticates a login token (a jwt): validated (signature, expiry,
/// iss / aud), and its subject must be the id of a user on the
/// database ([check_credential_user_id]). Doesn't load the user.
///
/// The api keys and signing keys of a database from before v3 log
/// nobody in. Uncounted by the auth rate limit: there is nothing to
/// guess, and a forgotten script would lock out everyone behind its
/// ip.
fn resolve_session(
  auth: RequestAuthentication,
) -> mogh_error::Result<Session> {
  let RequestAuthentication::Jwt(jwt) = auth else {
    return Err(
      anyhow!("Invalid client credentials")
        .status_code(StatusCode::UNAUTHORIZED)
        .uncounted(),
    );
  };
  let claims = TeguAuthImpl
    .jwt_provider()
    .decode_claims(&jwt)
    .status_code(StatusCode::UNAUTHORIZED)?;
  check_credential_user_id(&claims.sub)?;
  Ok(Session::new(claims.sub, &jwt, claims.iat, claims.exp))
}

/// Authenticates the credentials of a request ([resolve_session]) to
/// the user, who must be one who can log in ([get_credential_user]),
/// and whose login session hasn't ended ([session::check]). Gives the
/// session too, for a connection which outlives the request
/// ([check_open_session]).
pub async fn authenticate_session(
  auth: RequestAuthentication,
) -> mogh_error::Result<(User, Session)> {
  let session = resolve_session(auth)?;
  let user = get_credential_user(&session.user_id).await?;
  session::check(&user, &session)?;
  Ok((user, session))
}

/// For a connection which outlives its login (a websocket): whether
/// the session which opened it still authenticates. Refused once its
/// token expired, the session ended (log out everywhere, a credential
/// change elsewhere), or the user can't log in any more. A server
/// error is no refusal: the check itself failed, eg. as the database
/// can't be reached.
pub async fn check_open_session(
  session: &Session,
) -> mogh_error::Result<()> {
  if session.expires <= unix_seconds() {
    return Err(
      anyhow!("The login has expired. Log in again.")
        .status_code(StatusCode::UNAUTHORIZED),
    );
  }
  let user = get_credential_user(&session.user_id).await?;
  session::check(&user, session)
}

fn unix_seconds() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|since| since.as_secs())
    .unwrap_or_default()
}

/// Refuses (401) a login token naming a user id which isn't the id of
/// a user on the database. So a token signed with a leaked or guessed
/// secret can't name a built in admin user (eg. `System`), or a user
/// by username.
fn check_credential_user_id(user_id: &str) -> mogh_error::Result<()> {
  if ObjectId::from_str(user_id).is_ok()
    && admin_service_user(user_id).is_none()
  {
    Ok(())
  } else {
    Err(
      anyhow!("Invalid user credentials")
        .status_code(StatusCode::UNAUTHORIZED),
    )
  }
}

/// Authenticates the requests of `router` with the auth server's
/// `authenticate_request` ([TeguAuthImpl::handle_request_authentication]).
/// Every router of authenticated requests goes through this.
///
/// Its failures count against the auth rate limit, except the
/// refusals which are no guesses, marked uncounted: an ended login
/// session ([session::SessionEnded]), an account which can't log in
/// ([get_credential_user]), an api key ([resolve_session]), and server
/// errors.
pub fn authenticated(router: axum::Router) -> axum::Router {
  router.layer(axum::middleware::from_fn(
    mogh_auth_server::middleware::authenticate_request::<
      TeguAuthImpl,
      true,
    >,
  ))
}

/// A server error (eg. the database unreachable) while authenticating
/// a request, whose caller isn't known yet: logged, and answered
/// with a bare 500, without the details (which can name internal
/// hosts).
pub fn authentication_failed(e: anyhow::Error) -> mogh_error::Error {
  error!("Failed to authenticate request | {e:#}");
  anyhow!("Failed to authenticate request").into()
}

/// Loads the user a login session (or a login in progress) names. One
/// who can't log in (any more) no longer authenticates (401), nor does
/// one deleted since: the sessions of the other accounts of a
/// database from before v3 end with the upgrade. Uncounted by the auth
/// rate limit: the token is one Core issued. Failing to query the user
/// is [authentication_failed], not a refused credential.
async fn get_credential_user(
  user_id: &str,
) -> mogh_error::Result<User> {
  accounts::find_by_id(user_id)
    .await
    .map_err(authentication_failed)?
    .filter(|(_, log_in)| *log_in == LogIn::Yes)
    .map(|(user, _)| user)
    .ok_or_else(|| {
      anyhow!("Invalid user credentials")
        .status_code(StatusCode::UNAUTHORIZED)
        .uncounted()
    })
}

/// Stores the first account, the admin, and gives its id.
async fn insert_admin(
  username: String,
  hashed_password: String,
) -> mogh_error::Result<String> {
  let user = User::new(NewUserParams {
    username,
    enabled: true,
    admin: true,
    super_admin: true,
    config: UserConfig::Local {
      password: hashed_password,
    },
    updated_at: tegu_timestamp(),
  });
  let user_id = db_client()
    .users
    .insert_one(user)
    .await
    .map_err(|e| {
      username_write_error(e, "Failed to create user on database")
    })?
    .inserted_id
    .as_object_id()
    .context("The 'inserted_id' is not ObjectId")?
    .to_string();
  accounts::set_exist();
  Ok(user_id)
}

/// Creates the admin the config names, under the rules of a sign up.
/// Not as one: those are refused then ([accounts::may_sign_up]). For
/// the startup, before Core serves requests, while no user exists.
pub async fn create_init_admin(
  username: &str,
  password: &str,
) -> anyhow::Result<()> {
  let auth = TeguAuthImpl;
  auth.validate_username(username).map_err(|e| e.error)?;
  auth.validate_new_username(username).map_err(|e| e.error)?;
  validate_password(password)?;
  let hashed_password = database::hash_password(password)?;
  insert_admin(username.to_string(), hashed_password)
    .await
    .map_err(|e| e.error)?;
  Ok(())
}

/// Serializes the sign ups made while no user exists: each would
/// make its user the admin. Within one Core process, set
/// `init_admin_username` to rule the race out entirely.
static FIRST_USER_LOCK: tokio::sync::Mutex<()> =
  tokio::sync::Mutex::const_new(());

/// The refusal of a sign up which was only let through as the first
/// user, after another sign up became the first user.
fn registration_disabled() -> mogh_error::Error {
  anyhow!("User registration is disabled")
    .status_code(StatusCode::FORBIDDEN)
}

/// The error of writing a username: inserting a new user (a sign up)
/// or renaming one. The auth server checked the name was free, but
/// two sign ups (or renames) of the same name at the same time both
/// pass that check, and the unique index on the username refuses the
/// later write: that is answered `taken` (a `409`), not a `500`.
/// Any other error is a server error, with `context`.
fn username_write_error(
  e: impl Into<anyhow::Error>,
  context: &'static str,
) -> mogh_error::Error {
  let e = e.into();
  if is_duplicate_key_error(&e) {
    anyhow!("Username already taken")
      .status_code(StatusCode::CONFLICT)
  } else {
    e.context(context).into()
  }
}

/// Loads the user with decrypted 2fa credentials for the auth server,
/// for one who gave the password already: refused when they can't be
/// decrypted, without a word on the account or the way out, which is
/// in the log.
pub(crate) async fn load_auth_user(
  user: User,
) -> mogh_error::Result<BoxAuthUser> {
  let user = AuthUser::load(&user)
    .inspect_err(|e| log_unreadable_2fa(&user, e))
    .context(
      "Failed to read the two-factor login. Core's log says why, and what to do.",
    )
    .status_code(StatusCode::INTERNAL_SERVER_ERROR)?;
  Ok(Box::new(user) as BoxAuthUser)
}

fn log_unreadable_2fa(user: &User, e: &anyhow::Error) {
  error!(
    "The two-factor login of user '{}' can't be read, so nobody can log in as them. 'core clear-2fa <username>' switches it off | {e:#}",
    user.username
  );
}

/// The user a local login names (`find_user_with_username`), as the
/// database `found` it, loaded for the auth server: `None` when there
/// is none. One who can't log in is given without a password
/// ([AuthUser::without_log_in]): refused as an unknown name is, after
/// the same work.
///
/// One whose 2fa credentials can't be decrypted is given with a
/// second factor nobody can complete
/// ([AuthUser::with_unreadable_2fa]): the password is checked first,
/// so a wrong one gets the same answer as for any other name. So is
/// one whose document can't be read at all ([accounts::Unreadable]).
///
/// A failed query is answered "Failed to query database for
/// user" (what the `/auth` routes show of it, the driver's message
/// can name the database host).
pub(crate) async fn login_user(
  found: anyhow::Result<Option<(User, LogIn)>>,
) -> mogh_error::Result<Option<BoxAuthUser>> {
  let found = match found.map_err(|e| e.downcast::<Unreadable>()) {
    Ok(found) => found,
    Err(Ok(unreadable)) => {
      error!("{unreadable}");
      let user = AuthUser::with_unreadable_2fa(unreadable.user);
      return Ok(Some(Box::new(user)));
    }
    Err(Err(e)) => {
      return Err(
        e.context("Failed to query database for user").into(),
      );
    }
  };
  match found {
    None => Ok(None),
    Some((user, LogIn::Yes)) => {
      let user = AuthUser::load(&user).unwrap_or_else(|e| {
        log_unreadable_2fa(&user, &e);
        AuthUser::with_unreadable_2fa(user)
      });
      Ok(Some(Box::new(user)))
    }
    Some((user, _)) => {
      Ok(Some(Box::new(AuthUser::without_log_in(user))))
    }
  }
}

/// Who issues the logins and whom they are for, and the name an
/// authenticator app shows for a new entry. An entry from before keeps
/// its label, and its codes keep working.
const APP_NAME: &str = "Tegu";

pub struct TeguAuthImpl;

impl AuthImpl for TeguAuthImpl {
  fn new() -> Self {
    Self
  }

  fn app_name(&self) -> &'static str {
    APP_NAME
  }

  fn host(&self) -> &str {
    &core_config().host
  }

  /// Measured from the login behind the session (its `iat`).
  fn reauthentication_window_secs(&self) -> u64 {
    core_config().reauthentication_window_seconds
  }

  fn get_user(
    &self,
    user_id: String,
  ) -> DynFuture<mogh_error::Result<BoxAuthUser>> {
    Box::pin(async move {
      let user = get_credential_user(&user_id).await?;
      load_auth_user(user).await
    })
  }

  fn handle_request_authentication(
    &self,
    auth: RequestAuthentication,
    _ip: IpAddr,
    // Always: whoever can log in is enabled.
    _require_user_enabled: bool,
    mut req: axum::extract::Request,
  ) -> DynFuture<mogh_error::Result<axum::extract::Request>> {
    Box::pin(async move {
      let (mut user, _) = authenticate_session(auth).await?;
      // Sanitize the user for safety before
      // attaching to the request handlers.
      user.sanitize();
      req.extensions_mut().insert(user);
      Ok(req)
    })
  }

  /// Used by the auth management api, which loads the user after
  /// this ([AuthImpl::get_user]), but not the session.
  fn get_user_id_from_request_authentication(
    &self,
    auth: RequestAuthentication,
    _ip: IpAddr,
  ) -> DynFuture<mogh_error::Result<String>> {
    Box::pin(async move {
      authenticate_session(auth).await.map(|(user, _)| user.id)
    })
  }

  /// Asked before a sign up, which is only let through when no user
  /// exists. Never when the config names the admin
  /// ([accounts::may_sign_up]).
  fn no_users_exist(&self) -> DynFuture<mogh_error::Result<bool>> {
    Box::pin(async {
      Ok(accounts::may_sign_up() && accounts::none_stored().await?)
    })
  }

  fn locked_usernames(&self) -> &'static [String] {
    &core_config().lock_login_credentials_for
  }

  fn registration_disabled(&self) -> bool {
    self.local_registration_disabled()
  }

  /// Only the first account signs up, as the admin, and not when the
  /// config names one. Tells the login page whether to offer it. The
  /// sign up itself asks the database again ([Self::no_users_exist]).
  fn local_registration_disabled(&self) -> bool {
    !accounts::may_sign_up() || accounts::any_exist()
  }

  // =========
  // = STATE =
  // =========

  /// Checked at startup ([check_jwt_provider]), before any request.
  fn jwt_provider(&self) -> &JwtProvider {
    JWT_PROVIDER
      .as_ref()
      .expect("The jwt provider is checked at startup")
  }

  fn passkey_provider(&self) -> Option<&PasskeyProvider> {
    static PASSKEY_PROVIDER: LazyLock<Option<PasskeyProvider>> =
      LazyLock::new(|| {
        PasskeyProvider::new(&core_config().host)
          .inspect_err(|e| {
            warn!("Invalid 'host' for passkey provider | {e:#}")
          })
          .ok()
      });
    PASSKEY_PROVIDER.as_ref()
  }

  fn general_rate_limiter(&self) -> &RateLimiter {
    &GENERAL_RATE_LIMITER
  }

  fn record_login(
    &self,
    login: Login,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      audit::record_login(login).await;
      Ok(())
    })
  }

  /// The changes of how the user logs in which end the user's other
  /// login sessions, keeping the one which made it ([session]).
  fn credentials_changed(
    &self,
    user_id: String,
    change: CredentialChange,
    kept_jwt: Option<String>,
  ) -> DynFuture<mogh_error::Result<()>> {
    // Every change of this kind: someone changing the password or
    // 2FA because a token leaked expects it to stop working.
    // Exhaustive: a new kind of change is a decision to make here.
    match change {
      CredentialChange::Password
      | CredentialChange::TotpEnrolled
      | CredentialChange::TotpUnenrolled
      | CredentialChange::PasskeyEnrolled
      | CredentialChange::PasskeyUnenrolled
      | CredentialChange::LocalLoginUnlinked
      | CredentialChange::ExternalLoginUnlinked { .. }
      | CredentialChange::ExternalSkip2faChanged { .. } => {}
    }
    Box::pin(async move {
      session::end_other_sessions(&user_id, kept_jwt.as_deref())
        .await
        .map_err(Into::into)
    })
  }

  // ==============
  // = LOCAL AUTH =
  // ==============

  fn local_login_rate_limiter(&self) -> &RateLimiter {
    &LOCAL_LOGIN_RATE_LIMITER
  }

  fn sign_up_local_user(
    &self,
    username: String,
    hashed_password: String,
    no_users_exist: bool,
  ) -> DynFuture<mogh_error::Result<String>> {
    Box::pin(async move {
      let _first_user = FIRST_USER_LOCK.lock().await;
      if !no_users_exist || !TeguAuthImpl.no_users_exist().await? {
        return Err(registration_disabled());
      }
      insert_admin(username, hashed_password).await
    })
  }

  fn find_user_with_username(
    &self,
    username: String,
  ) -> DynFuture<mogh_error::Result<Option<BoxAuthUser>>> {
    Box::pin(async move {
      login_user(accounts::find_by_username(&username).await).await
    })
  }

  fn update_user_username(
    &self,
    user_id: String,
    username: String,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      let update = doc! { "$set": { "username": username } };

      update_one_by_id(&db_client().users, &user_id, update, None)
        .await
        .map_err(|e| {
          username_write_error(
            e,
            "Failed to update user username on database.",
          )
        })?;

      Ok(())
    })
  }

  /// A new username (a sign up, or a rename) can't be the name of
  /// a built in user (`System`, `Procedure`, `Action`, ...), as the
  /// history shows them by it (`400`). Not at login: a user who took
  /// such a name before keeps logging in.
  fn validate_new_username(
    &self,
    username: &str,
  ) -> mogh_error::Result<()> {
    if User::is_service_user(username) {
      return Err(
        anyhow!(
          "Username '{username}' is the name of a built in user"
        )
        .status_code(StatusCode::BAD_REQUEST),
      );
    }
    Ok(())
  }

  fn validate_password(
    &self,
    password: &str,
  ) -> mogh_error::Result<()> {
    validate_password(password).status_code(StatusCode::BAD_REQUEST)
  }

  fn update_user_password(
    &self,
    user_id: String,
    hashed_password: String,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      let user = get_user(&user_id).await?;
      // The other sessions end with credentials_changed.
      db_client()
        .set_user_hashed_password(&user, hashed_password, None)
        .await?;
      Ok(())
    })
  }

  // ===============
  // = PASSKEY 2FA =
  // ===============

  fn update_user_stored_passkey(
    &self,
    user_id: String,
    passkey: Option<Passkey>,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      let update = if let Some(passkey) = passkey {
        let passkey = serde_json::to_string(&passkey)
          .context("Failed to serialize passkey")?;
        let passkey =
          encryption::seal(&passkey, USER_PASSKEY, &user_id)?;
        doc! {
          "$set": {
            "passkey.passkey": passkey,
            "passkey.created_at": tegu_timestamp()
          }
        }
      } else {
        doc! {
          "$set": {
            "passkey.passkey": null,
            "passkey.created_at": 0
          }
        }
      };

      // Enrolling / unenrolling ends the other sessions, through
      // credentials_changed.
      update_one_by_id(&db_client().users, &user_id, update, None)
        .await
        .context(
          "Failed to update user passkey options on database",
        )?;

      Ok(())
    })
  }

  /// After a passkey login: the same passkey with the counter the
  /// authenticator reported. Only the passkey changes, it was enrolled
  /// when it was (`created_at`), and no session ends.
  fn update_user_passkey_counter(
    &self,
    user_id: String,
    passkey: Passkey,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      let passkey = serde_json::to_string(&passkey)
        .context("Failed to serialize passkey")?;
      let passkey =
        encryption::seal(&passkey, USER_PASSKEY, &user_id)?;
      update_one_by_id(
        &db_client().users,
        &user_id,
        doc! { "$set": { "passkey.passkey": passkey } },
        None,
      )
      .await
      .context("Failed to update user passkey on database")?;
      Ok(())
    })
  }

  // ============
  // = TOTP 2FA =
  // ============

  fn update_user_stored_totp(
    &self,
    user_id: String,
    totp_secret: String,
    hashed_recovery_codes: Vec<String>,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      let totp_secret =
        encryption::seal(&totp_secret, USER_TOTP_SECRET, &user_id)?;
      let recovery_codes = hashed_recovery_codes
        .iter()
        .map(|code| {
          encryption::seal(code, USER_TOTP_RECOVERY_CODES, &user_id)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
      update_one_by_id(
        &db_client().users,
        &user_id,
        doc! {
          "$set": {
            "totp.secret": totp_secret,
            "totp.confirmed_at": tegu_timestamp(),
            "totp.recovery_codes": recovery_codes,
          }
        },
        None,
      )
      .await
      .context("Failed to update user totp fields on database")?;
      Ok(())
    })
  }

  fn remove_user_stored_totp(
    &self,
    user_id: String,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      update_one_by_id(
        &db_client().users,
        &user_id,
        doc! {
          "$set": {
            "totp.secret": "",
            "totp.confirmed_at": 0,
            "totp.recovery_codes": [],
          }
        },
        None,
      )
      .await
      .context("Failed to clear user totp fields on database")?;
      Ok(())
    })
  }

  fn consume_totp_step(
    &self,
    user_id: String,
    step: u64,
  ) -> DynFuture<mogh_error::Result<bool>> {
    Box::pin(async move {
      // Persist the last accepted TOTP step on the user, so a code
      // cannot be replayed within its window across Core restarts.
      // The filter + update is a single atomic operation.
      let step = step as i64;
      let user_id = ObjectId::from_str(&user_id)
        .context("User id is not valid ObjectId")?;
      let res = db_client()
        .users
        .update_one(
          doc! {
            "_id": user_id,
            "$or": [
              { "totp.last_step": { "$exists": false } },
              { "totp.last_step": { "$lt": step } },
            ]
          },
          doc! { "$set": { "totp.last_step": step } },
        )
        .await
        .context(
          "Failed to update user totp last step on database",
        )?;
      Ok(res.matched_count == 1)
    })
  }

  fn remove_totp_recovery_code(
    &self,
    user_id: String,
    hashed_code: String,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async move {
      // The codes are stored encrypted (with random nonces),
      // so find the stored value of the used code first.
      let id = ObjectId::from_str(&user_id)
        .context("User id is not valid ObjectId")?;
      // A key rotation re-encrypts the stored codes, changing
      // their stored values under the pull: find the code again.
      for attempt in 0..3 {
        let user = get_user(&user_id).await?;
        let Some(stored) =
          user.totp.recovery_codes.iter().find(|stored| {
            encryption::open(
              stored,
              USER_TOTP_RECOVERY_CODES,
              &user_id,
            )
            .is_ok_and(|code| code.as_str() == hashed_code)
          })
        else {
          // Gone since the first attempt: another request used it.
          let error = if attempt == 0 {
            "Invalid recovery code"
          } else {
            "Recovery code already used"
          };
          return Err(
            anyhow!(error).status_code(StatusCode::UNAUTHORIZED),
          );
        };
        // Only the request which removes the code may use it.
        let res = db_client()
          .users
          .update_one(
            doc! { "_id": id, "totp.recovery_codes": stored },
            doc! { "$pull": { "totp.recovery_codes": stored } },
          )
          .await
          .context(
            "Failed to remove used totp recovery code on database",
          )?;
        if res.modified_count == 1 {
          return Ok(());
        }
      }
      Err(
        anyhow!("Recovery code already used")
          .status_code(StatusCode::UNAUTHORIZED),
      )
    })
  }

  // ===========
  // = REMOVED =
  // ===========

  // v3 has no logins through GitHub, Google or OIDC, no api keys and
  // no signing keys (off by default). The auth server still has their
  // requests: it finds none stored, and none is created.

  fn update_user_external_skip_2fa(
    &self,
    _user_id: String,
    _external_skip_2fa: bool,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async { Err(not_available()) })
  }

  fn find_api_key(
    &self,
    _key: String,
  ) -> DynFuture<mogh_error::Result<Option<StoredApiKey>>> {
    Box::pin(async { Ok(None) })
  }

  fn create_api_key(
    &self,
    _user_id: String,
    _body: CreateApiKey,
    _key: String,
    _hashed_secret: String,
  ) -> DynFuture<mogh_error::Result<()>> {
    Box::pin(async { Err(not_available()) })
  }
}

fn not_available() -> mogh_error::Error {
  anyhow!("Komodo only has the login with a password")
    .status_code(StatusCode::BAD_REQUEST)
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Zero attempts with the limiter on stops Core (a lockout), a zero
  /// window is warned about once (the limiter off in effect) and
  /// starts, and `auth_rate_limit_disabled` makes both count for
  /// nothing.
  #[test]
  fn auth_rate_limit_settings_are_checked_at_startup() {
    // The defaults.
    assert_eq!(check_auth_rate_limit(false, 5, 15).unwrap(), None);
    let warning =
      check_auth_rate_limit(false, 5, 0).unwrap().unwrap();
    assert!(warning.contains("off in effect"), "{warning}");
    assert!(
      warning.contains("'auth_rate_limit_disabled'"),
      "{warning}"
    );
    let e = check_auth_rate_limit(false, 0, 15).unwrap_err();
    assert!(e.to_string().contains("at least 1"), "{e}");
    assert!(check_auth_rate_limit(false, 0, 0).is_err());
    for (max_attempts, window_seconds) in
      [(5, 15), (5, 0), (0, 15), (0, 0)]
    {
      assert_eq!(
        check_auth_rate_limit(true, max_attempts, window_seconds)
          .unwrap(),
        None
      );
    }
  }

  /// A jwt subject must be a database user id:
  /// never a built in admin user by reserved id or name, nor a
  /// user by username.
  #[test]
  fn credential_user_id_must_be_a_database_user_id() {
    let id = ObjectId::new().to_hex();
    assert!(check_credential_user_id(&id).is_ok());
    for id in [
      "System",
      "000000000000000000000000",
      "000000000000000000000002",
      "Action",
      "admin",
      "",
    ] {
      let e = check_credential_user_id(id).unwrap_err();
      assert_eq!(e.status, StatusCode::UNAUTHORIZED, "{id}");
    }
  }

  fn api_key() -> RequestAuthentication {
    RequestAuthentication::ApiKey {
      key: String::from("K_old_K"),
      secret: String::from("S_old_S"),
    }
  }

  const LOCALHOST: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

  /// The refusals which are no guesses (an ended login session, an
  /// api key) never use up the client's auth rate limit budget, while
  /// a bad credential does. Counted, a log out everywhere or a
  /// forgotten script would lock everyone behind the ip out.
  #[tokio::test]
  async fn refusals_which_are_no_guesses_are_not_counted() {
    use mogh_rate_limit::WithFailureRateLimit as _;
    use tegu_client::entities::user::UserSessions;
    let limiter = RateLimiter::new(false, 2, Duration::from_secs(60));
    let ended = User {
      sessions: UserSessions {
        valid_after: 100,
        kept: String::new(),
      },
      ..Default::default()
    };
    let old_session =
      Session::new(String::new(), "old-token", 50, u64::MAX);
    for _ in 0..5 {
      let e = async { session::check(&ended, &old_session) }
        .with_failure_rate_limit_using_ip(&limiter, &LOCALHOST)
        .await
        .unwrap_err();
      assert_eq!(e.status, StatusCode::UNAUTHORIZED);
      let e = async { resolve_session(api_key()) }
        .with_failure_rate_limit_using_ip(&limiter, &LOCALHOST)
        .await
        .unwrap_err();
      assert_eq!(e.status, StatusCode::UNAUTHORIZED);
    }
    // A bad credential uses up the budget.
    let bad = || async {
      Err::<(), _>(
        anyhow!("Invalid user credentials")
          .status_code(StatusCode::UNAUTHORIZED),
      )
    };
    for status in [
      StatusCode::UNAUTHORIZED,
      StatusCode::UNAUTHORIZED,
      StatusCode::TOO_MANY_REQUESTS,
    ] {
      let e = bad()
        .with_failure_rate_limit_using_ip(&limiter, &LOCALHOST)
        .await
        .unwrap_err();
      assert_eq!(e.status, status);
    }
  }

  /// A socket opened with a login token closes once the token expired
  /// (K1-1).
  #[tokio::test]
  async fn sockets_end_with_their_login() {
    let expired = Session::new(
      ObjectId::new().to_hex(),
      "token",
      1,
      unix_seconds() - 1,
    );
    let e = check_open_session(&expired).await.unwrap_err();
    assert_eq!(e.status, StatusCode::UNAUTHORIZED);
    assert!(e.error.to_string().contains("expired"), "{:#}", e.error);
  }

  /// Two sign ups (or renames) of one username at the same time both
  /// pass the auth server's check that it is free, and the unique
  /// index refuses the later write: answered `409` as a taken name,
  /// not a `500`, also through a context; other errors stay `500`.
  #[test]
  fn concurrent_usernames_are_conflicts() {
    use database::mungos::mongodb::error::{
      Error as DbError, ErrorKind, WriteError, WriteFailure,
    };
    let duplicate = || {
      let write_error: WriteError =
        serde_json::from_value(serde_json::json!({
          "code": 11000,
          "errmsg": "E11000 duplicate key error collection: komodo.User index: username_1",
        }))
        .unwrap();
      DbError::from(ErrorKind::Write(WriteFailure::WriteError(
        write_error,
      )))
    };
    let e = username_write_error(
      duplicate(),
      "Failed to create user on database",
    );
    assert_eq!(e.status, StatusCode::CONFLICT);
    assert_eq!(e.error.to_string(), "Username already taken");
    // As update_one_by_id returns it.
    let e = username_write_error(
      anyhow::Error::from(duplicate())
        .context("failed at mongo update_one"),
      "Failed to update user username on database.",
    );
    assert_eq!(e.status, StatusCode::CONFLICT);
    let e = username_write_error(
      anyhow!("connection refused"),
      "Failed to create user on database",
    );
    assert_eq!(e.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
      e.error.to_string(),
      "Failed to create user on database"
    );
  }

  /// New usernames can't be the name of a built in user (`System`,
  /// `Procedure`, `Action`): the auth server refuses them through this
  /// hook at a sign up and a rename.
  /// A login only runs `validate_username`: a user who took such a
  /// name before keeps logging in.
  #[test]
  fn built_in_usernames_are_refused_for_new_names_only() {
    for name in ["System", "Procedure", "Action"] {
      let e = TeguAuthImpl.validate_new_username(name).unwrap_err();
      assert_eq!(e.status, StatusCode::BAD_REQUEST, "{name}");
      TeguAuthImpl.validate_username(name).unwrap();
    }
    for name in ["system", "action-runner", "ci-bot"] {
      TeguAuthImpl.validate_new_username(name).unwrap();
    }
  }

  /// Everyone logs in once more after the upgrade from 2.4, whose
  /// logins were issued by "Komodo" with the same secret.
  #[test]
  fn logins_are_issued_by_and_for_tegu() {
    let secret = "x".repeat(32);
    let ours = jwt_provider(&secret, 60_000).unwrap();
    let jwt = ours.encode_sub("user").unwrap().jwt;
    assert_eq!(ours.decode_sub(&jwt).unwrap(), "user");
    let provider = |name: &str| {
      JwtProvider::try_new(secret.as_bytes(), 60_000)
        .unwrap()
        .with_iss(name)
        .with_aud(name)
    };
    assert_eq!(provider("Tegu").decode_sub(&jwt).unwrap(), "user");
    let of_2_4 = provider("Komodo").encode_sub("user").unwrap().jwt;
    ours.decode_sub(&of_2_4).unwrap_err();
    assert_eq!(TeguAuthImpl.app_name(), "Tegu");
  }

  /// A configured `jwt_secret` under 32 bytes stops Core, the error
  /// naming the length, never the secret. An empty one (or the
  /// compose example) gets a random secret.
  #[test]
  fn short_jwt_secrets_are_refused() {
    let e = jwt_provider("komodo2024", 1_000).err().unwrap();
    let e = format!("{e:#}");
    assert!(e.contains("at least 32"), "{e}");
    assert!(e.contains("10 bytes"), "{e}");
    assert!(!e.contains("komodo2024"), "{e}");
    jwt_provider(&"x".repeat(32), 1_000).unwrap();
    jwt_provider("", 1_000).unwrap();
    jwt_provider(EXAMPLE_JWT_SECRET, 1_000).unwrap();
  }
}
