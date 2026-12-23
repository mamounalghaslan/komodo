//! Ending users' login sessions (the login tokens of the UI). A
//! session issued before the user's
//! [UserSessions::valid_after] is refused, except the
//! [UserSessions::kept] one.
//!
//! - A change of how the user logs in through the auth api (the
//!   password changed, 2FA enrolled or removed: the auth server
//!   reports them to `AuthImpl::credentials_changed`) ends the user's
//!   other sessions,
//!   and keeps the one which made it, so the UI isn't logged out while
//!   it shows eg. the new recovery codes ([end_other_sessions]). A
//!   session issued in the second of the change ends too: the cutoff
//!   is the next second.
//! - `EndUserSessions` ends all of the user's sessions (log out
//!   everywhere).
//! - `core set-password` and `core clear-2fa` end all of the user's
//!   sessions.
//!
//! The sessions of an account which can no longer log in are refused
//! before this, by [super::authenticate_session].
//!
//! [UserSessions::valid_after]: komodo_client::entities::user::UserSessions::valid_after
//! [UserSessions::kept]: komodo_client::entities::user::UserSessions::kept

use std::fmt;

use anyhow::Context as _;
use database::{
  bson::{Document, doc},
  end_sessions_set,
  mungos::by_id::update_one_by_id,
};
use komodo_client::entities::user::User;
use mogh_error::{AddStatusCodeError as _, StatusCode};
use sha2::{Digest as _, Sha256};

use crate::state::db_client;

/// The login session a request authenticated with:
/// whose it is, and its login token's issue time, expiry and hash.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
  pub user_id: String,
  /// When the login token was issued, unix seconds.
  pub issued_at: u64,
  /// When the login token expires, unix seconds: a connection which
  /// outlives the request (a websocket) closes then
  /// ([super::check_open_session]).
  pub expires: u64,
  /// The SHA-256 (hex) of the login token.
  pub hash: String,
}

impl Session {
  pub fn new(
    user_id: String,
    jwt: &str,
    issued_at: u64,
    expires: u64,
  ) -> Session {
    Session {
      user_id,
      issued_at,
      expires,
      hash: Session::hash(jwt),
    }
  }

  /// The SHA-256 (hex) of a login token, as stored to keep it.
  fn hash(jwt: &str) -> String {
    Sha256::digest(jwt.as_bytes())
      .iter()
      .map(|byte| format!("{byte:02x}"))
      .collect()
  }
}

/// Refuses (401, [SessionEnded]) a login session which the user's
/// sessions ended.
pub fn check(
  user: &User,
  session: &Session,
) -> mogh_error::Result<()> {
  let valid_after =
    u64::try_from(user.sessions.valid_after).unwrap_or_default();
  let kept = !user.sessions.kept.is_empty()
    && session.hash == user.sessions.kept;
  if session.issued_at >= valid_after || kept {
    return Ok(());
  }
  Err(SessionEnded::error())
}

/// The refusal of a login session which the user's sessions ended.
/// Marked [uncounted][mogh_error::Error::uncounted], so the auth
/// rate limit doesn't count it: the token is one Core issued, just
/// ended, and after a log out everywhere every open tab and device of
/// the user (often behind one ip) is refused at once, which would lock
/// everyone sharing the ip out for a while.
#[derive(Debug, Clone, Copy)]
pub struct SessionEnded;

impl fmt::Display for SessionEnded {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("The session has ended. Log in again.")
  }
}

impl std::error::Error for SessionEnded {}

impl SessionEnded {
  fn error() -> mogh_error::Error {
    anyhow::Error::from(SessionEnded)
      .status_code(StatusCode::UNAUTHORIZED)
      .uncounted()
  }
}

/// Ends the user's other login sessions, those issued before the
/// next second, except the session of `kept_jwt` (the token of the
/// request which changed the user's credentials).
pub async fn end_other_sessions(
  user_id: &str,
  kept_jwt: Option<&str>,
) -> anyhow::Result<()> {
  update_one_by_id(
    &db_client().users,
    user_id,
    doc! { "$set": end_other_sessions_set(kept_jwt) },
    None,
  )
  .await
  .context("Failed to end the user's other sessions on database")?;
  Ok(())
}

/// The `$set` of [end_other_sessions].
fn end_other_sessions_set(kept_jwt: Option<&str>) -> Document {
  end_sessions_set(kept_jwt.map(Session::hash).as_deref())
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::user::UserSessions;

  use super::*;

  fn user(valid_after: i64, kept: &str) -> User {
    User {
      sessions: UserSessions {
        valid_after,
        kept: kept.to_string(),
      },
      ..Default::default()
    }
  }

  fn session(jwt: &str, issued_at: u64, expires: u64) -> Session {
    Session::new(String::new(), jwt, issued_at, expires)
  }

  #[test]
  fn sessions_before_the_cutoff_end_except_the_kept_one() {
    let old = session("old-token", 100, u64::MAX);
    let current = session("current-token", 150, u64::MAX);
    let new = session("new-token", 200, u64::MAX);
    // No cutoff yet.
    assert!(check(&user(0, ""), &old).is_ok());
    // Everything before 200 ended, issued at 200 or later is valid.
    let all_ended = user(200, "");
    for ended in [&old, &current] {
      let e = check(&all_ended, ended).unwrap_err();
      assert_eq!(e.status, StatusCode::UNAUTHORIZED);
      // Answered without counting against the auth rate limit.
      assert!(e.is_uncounted());
    }
    assert!(check(&all_ended, &new).is_ok());
    // The session which changed the password stays.
    let kept = user(200, &current.hash);
    assert!(check(&kept, &current).is_ok());
    assert!(check(&kept, &old).is_err());
  }

  #[test]
  fn session_hashes_are_sha256_hex() {
    let session = session("abc", 1, u64::MAX);
    assert_eq!(
      session.hash,
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
  }

  /// A credential change ends every session before the next second
  /// but the one which made it: the kept token is recognized by the
  /// check of its later requests.
  #[test]
  fn other_sessions_end_the_changing_one_stays() {
    let set = end_other_sessions_set(Some("current-token"));
    let user = user(
      set.get_i64("sessions.valid_after").unwrap(),
      set.get_str("sessions.kept").unwrap(),
    );
    let now = user.sessions.valid_after as u64 - 1;
    let current = session("current-token", now, u64::MAX);
    let other = session("other-token", now, u64::MAX);
    assert!(check(&user, &current).is_ok());
    let e = check(&user, &other).unwrap_err();
    assert_eq!(e.status, StatusCode::UNAUTHORIZED);
    // A login after the change works.
    let later = session("later-token", now + 1, u64::MAX);
    assert!(check(&user, &later).is_ok());
    // Without a kept token (a recovery command) every session ends.
    let set = end_other_sessions_set(None);
    assert_eq!(set.get_str("sessions.kept").unwrap(), "");
  }
}
