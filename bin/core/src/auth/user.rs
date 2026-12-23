use anyhow::Context as _;
use komodo_client::entities::{JsonValue, user::User};
use mogh_auth_server::{passkey::Passkey, user::AuthUserImpl};
use zeroize::Zeroizing;

use crate::encryption::{
  self, USER_PASSKEY, USER_TOTP_RECOVERY_CODES, USER_TOTP_SECRET,
};

/// The [User] as the auth server sees it, with its
/// 2fa credentials decrypted.
pub struct AuthUser {
  user: User,
  totp_secret: Option<Zeroizing<String>>,
  totp_recovery_codes: Vec<String>,
  passkey: Option<Passkey>,
  can_log_in: bool,
}

impl AuthUser {
  /// Decrypts the users 2fa credentials.
  ///
  /// This fails closed: the auth server treats a user without
  /// passkey and TOTP secret as not enrolled in 2fa, so credentials
  /// which can't be decrypted or parsed must refuse the login,
  /// never skip the second factor. `core clear-2fa <user>` clears the
  /// 2fa of a user locked out this way.
  pub fn load(user: &User) -> anyhow::Result<AuthUser> {
    let totp_secret = if user.totp.secret.is_empty() {
      None
    } else {
      Some(
        encryption::open(
          &user.totp.secret,
          USER_TOTP_SECRET,
          &user.id,
        )
        .context("Failed to decrypt the users TOTP secret")?,
      )
    };
    let totp_recovery_codes = user
      .totp
      .recovery_codes
      .iter()
      .map(|code| {
        encryption::open(code, USER_TOTP_RECOVERY_CODES, &user.id)
          .map(|code| code.to_string())
      })
      .collect::<anyhow::Result<Vec<_>>>()
      .context("Failed to decrypt the users TOTP recovery codes")?;
    let passkey = match &user.passkey.passkey {
      None | Some(JsonValue::Null) => None,
      Some(JsonValue::String(sealed)) if sealed.is_empty() => None,
      Some(JsonValue::String(sealed)) => {
        let passkey =
          encryption::open(sealed, USER_PASSKEY, &user.id)
            .context("Failed to decrypt the users passkey")?;
        Some(
          serde_json::from_str(&passkey)
            .context("Invalid passkey on database")?,
        )
      }
      // Stored before passkeys were encrypted,
      // until the startup sweep encrypts it.
      Some(passkey) => Some(
        serde_json::from_value(passkey.clone())
          .context("Invalid passkey on database")?,
      ),
    };
    Ok(AuthUser {
      user: user.clone(),
      totp_secret,
      totp_recovery_codes,
      passkey,
      can_log_in: true,
    })
  }

  /// The user whose 2fa credentials can't be read ([Self::load]), or
  /// whose whole document can't ([Unreadable][super::Unreadable]), for
  /// the check of the password: as one with a TOTP secret, so the
  /// login goes on to the second factor. That one loads the user
  /// again, and fails as long as this does. An empty secret takes no
  /// code besides.
  pub fn with_unreadable_2fa(user: User) -> AuthUser {
    AuthUser {
      user,
      totp_secret: Some(Zeroizing::new(String::new())),
      totp_recovery_codes: Vec::new(),
      passkey: None,
      can_log_in: true,
    }
  }

  /// The user of an account which can't log in, as one without a
  /// password and 2fa. So a login naming it is refused as one naming
  /// no account, and its credentials aren't even decrypted: failing
  /// to would tell that the account exists.
  pub fn without_log_in(user: User) -> AuthUser {
    AuthUser {
      user,
      totp_secret: None,
      totp_recovery_codes: Vec::new(),
      passkey: None,
      can_log_in: false,
    }
  }
}

impl AuthUserImpl for AuthUser {
  fn id(&self) -> &str {
    &self.user.id
  }

  fn username(&self) -> &str {
    &self.user.username
  }

  fn hashed_password(&self) -> Option<&str> {
    if self.can_log_in {
      self.user.hashed_password()
    } else {
      None
    }
  }

  fn passkey(&self) -> Option<Passkey> {
    self.passkey.clone()
  }

  fn totp_secret(&self) -> Option<&str> {
    self.totp_secret.as_deref().map(String::as_str)
  }

  fn hashed_totp_recovery_codes(&self) -> &[String] {
    &self.totp_recovery_codes
  }

  /// None. So the auth server refuses to remove the password, the
  /// only way to log in (`400`).
  fn external_login_provider_ids(&self) -> Option<&[String]> {
    Some(&[])
  }

  fn is_enabled(&self) -> bool {
    self.can_log_in
  }

  // `is_admin` keeps the default (false): it only allows managing
  // login providers and trusted issuers, and there are none.
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::user::UserConfig;

  use super::*;

  /// An account which can't log in is as one without a password, even
  /// when its 2fa can't be decrypted.
  #[test]
  fn an_account_without_log_in_has_no_credentials() {
    let mut user = User {
      config: UserConfig::Local {
        password: String::from("hash"),
      },
      ..Default::default()
    };
    let can = AuthUser::load(&user).unwrap();
    assert_eq!(can.hashed_password(), Some("hash"));
    assert!(can.is_enabled());
    user.totp.secret = String::from("not encrypted with our key");
    let cannot = AuthUser::without_log_in(user);
    assert_eq!(cannot.hashed_password(), None);
    assert_eq!(cannot.totp_secret(), None);
    assert!(!cannot.is_enabled());
  }
}
