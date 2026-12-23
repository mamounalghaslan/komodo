//! Every login is recorded as a [LoginRecord], in its own collection
//! rather than as an Update.

use komodo_client::entities::{
  komodo_timestamp,
  login_record::{LoginRecord, LoginRecordKind, LoginSecondFactor},
};
use mogh_auth_server::{Login, SecondFactor};

use crate::state::db_client;

/// Stores the record of a login. Never fails the login,
/// errors are logged: by now a one time credential
/// (TOTP step, recovery code) may have been consumed.
/// All are logins with the password, the only kind there is.
pub async fn record_login(login: Login) {
  let ts = komodo_timestamp();
  let second_factor =
    login
      .second_factor
      .map(|second_factor| match second_factor {
        SecondFactor::Passkey => LoginSecondFactor::Passkey,
        SecondFactor::Totp => LoginSecondFactor::Totp,
        SecondFactor::TotpRecovery => LoginSecondFactor::TotpRecovery,
      });
  let record = LoginRecord {
    id: Default::default(),
    user_id: login.user_id,
    username: login.username,
    ip: login.ip.to_string(),
    ts,
    kind: LoginRecordKind::Local {},
    second_factor,
  };
  if let Err(e) = db_client().login_records.insert_one(&record).await
  {
    error!(
      "Failed to record login of user {} ({}) | {e:#}",
      record.username, record.user_id
    );
  }
}
