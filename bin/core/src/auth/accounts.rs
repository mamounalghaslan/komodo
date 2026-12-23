//! Which accounts can log in. Komodo has a single admin, while a
//! database from before 3.0 can hold any number of accounts.

use std::{
  str::FromStr as _,
  sync::atomic::{AtomicBool, Ordering},
};

use anyhow::Context as _;
use database::bson::{Document, doc, from_document, oid::ObjectId};
use futures_util::TryStreamExt as _;
use komodo_client::entities::user::{User, UserConfig};

use crate::{config::core_config, state::db_client};

/// What decides whether an account can log in.
#[derive(Debug, Clone, Copy, Default)]
pub struct Account {
  pub enabled: bool,
  pub super_admin: bool,
  pub admin: bool,
  /// A Service or Workload user, which never logs in itself.
  pub machine: bool,
  /// Also a password added to an account which signed up through
  /// GitHub, Google or OIDC.
  pub has_password: bool,
}

impl Account {
  /// Reads a stored User untyped, so it works on databases of every
  /// version.
  pub fn from_document(user: &Document) -> Account {
    let is = |field: &str| user.get_bool(field).unwrap_or_default();
    Account {
      enabled: is("enabled"),
      super_admin: is("super_admin"),
      admin: is("admin"),
      machine: matches!(kind(user), "Service" | "Workload"),
      has_password: !hashed_password(user).is_empty(),
    }
  }
}

/// The `config.type` of a stored User.
fn kind(user: &Document) -> &str {
  user
    .get_document("config")
    .and_then(|config| config.get_str("type"))
    .unwrap_or_default()
}

/// The password hash of a stored User, empty when there is none.
fn hashed_password(user: &Document) -> &str {
  let login = if kind(user) == "Local" {
    user.get_document("config")
  } else {
    user
      .get_document("linked_logins")
      .and_then(|logins| logins.get_document("Local"))
  };
  login
    .and_then(|login| login.get_document("data"))
    .and_then(|data| data.get_str("password"))
    .unwrap_or_default()
}

/// Whether an account can log in, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogIn {
  No,
  /// It could, but has no password: it only used GitHub, Google or
  /// OIDC. `core set-password` gives it one.
  NeedsPassword,
  Yes,
}

/// Which of all the accounts (`accounts`, in their order) can log in:
///
/// - the enabled super admins, or the enabled admins if there is no
///   enabled super admin,
/// - never a Service or Workload user, which don't count as a super
///   admin either,
/// - and only with a password. A super admin without one still comes
///   before the admins: who can log in must not change once a
///   password is set.
pub fn who_can_log_in(accounts: &[Account]) -> Vec<LogIn> {
  let person =
    |account: &Account| account.enabled && !account.machine;
  let super_admins = accounts
    .iter()
    .any(|account| person(account) && account.super_admin);
  accounts
    .iter()
    .map(|account| {
      let chosen = if super_admins {
        account.super_admin
      } else {
        account.admin
      };
      match (person(account) && chosen, account.has_password) {
        (false, _) => LogIn::No,
        (true, false) => LogIn::NeedsPassword,
        (true, true) => LogIn::Yes,
      }
    })
    .collect()
}

/// The error of an account which can log in, but whose stored User
/// can't be read. It says what to do, for the log only: it names the
/// account.
pub struct Unreadable {
  /// Only the id, the username and the password hash.
  pub user: User,
  reason: anyhow::Error,
  /// Without its two-factor login it could be read.
  is_2fa: bool,
}

impl Unreadable {
  fn new(
    user: User,
    mut stored: Document,
    reason: anyhow::Error,
  ) -> Unreadable {
    stored.remove("totp");
    stored.remove("passkey");
    Unreadable {
      user,
      reason,
      is_2fa: from_document::<User>(stored).is_ok(),
    }
  }
}

impl std::fmt::Display for Unreadable {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let way_out = if self.is_2fa {
      "'core clear-2fa <username>' switches off its two-factor login, which is what can't be read"
    } else {
      "Correct its document in the collection 'User' of the database, or restore a backup with 'core restore'"
    };
    write!(
      f,
      "The account '{}' can't be read from the database, so nobody can log in as it. {way_out} | {:#}",
      self.user.username, self.reason
    )
  }
}

/// Without the user, whose password hash stays out of every log.
impl std::fmt::Debug for Unreadable {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    std::fmt::Display::fmt(self, f)
  }
}

impl std::error::Error for Unreadable {}

/// The account with this username, and whether it can log in. The
/// error is [Unreadable] for one which could, but can't be read.
pub async fn find_by_username(
  username: &str,
) -> anyhow::Result<Option<(User, LogIn)>> {
  find(doc! { "username": username }, |user| {
    user.get_str("username") == Ok(username)
  })
  .await
}

/// The account with this id, and whether it can log in. Errors as
/// [find_by_username].
pub async fn find_by_id(
  id: &str,
) -> anyhow::Result<Option<(User, LogIn)>> {
  let Ok(id) = ObjectId::from_str(id) else {
    return Ok(None);
  };
  find(doc! { "_id": id }, |user| {
    user.get_object_id("_id") == Ok(id)
  })
  .await
}

/// Reads the account together with the ones it depends on, in one
/// query. So it is judged by [who_can_log_in] on a single state of
/// the database, and takes as long for an account which can log in as
/// for any other, or none.
///
/// Of one which can't log in only the id and the username are read:
/// nothing else is needed, and an account in the form of a version
/// long gone would fail to read. Such an error would tell that the
/// account exists.
async fn find(
  query: Document,
  is_wanted: impl Fn(&Document) -> bool,
) -> anyhow::Result<Option<(User, LogIn)>> {
  let users: Vec<Document> = db_client()
    .users
    .clone_with_type::<Document>()
    .find(doc! {
      "$or": [
        query,
        { "enabled": true, "super_admin": true },
        { "enabled": true, "admin": true },
      ]
    })
    .await
    .context("Failed to query database for users")?
    .try_collect()
    .await
    .context("Failed to query database for users")?;
  let accounts =
    users.iter().map(Account::from_document).collect::<Vec<_>>();
  let log_ins = who_can_log_in(&accounts);
  let Some((user, log_in)) = users
    .into_iter()
    .zip(log_ins)
    .find(|(user, _)| is_wanted(user))
  else {
    return Ok(None);
  };
  let id = user
    .get_object_id("_id")
    .context("Failed to read the user from database")?;
  let mut known = User {
    id: id.to_hex(),
    username: user
      .get_str("username")
      .unwrap_or_default()
      .to_string(),
    ..Default::default()
  };
  if log_in != LogIn::Yes {
    return Ok(Some((known, log_in)));
  }
  match from_document(user.clone()) {
    Ok(user) => Ok(Some((user, log_in))),
    Err(e) => {
      known.config = UserConfig::Local {
        password: hashed_password(&user).to_string(),
      };
      Err(Unreadable::new(known, user, e.into()).into())
    }
  }
}

/// Whether no account is stored, also none which can't be read.
pub async fn none_stored() -> anyhow::Result<bool> {
  let any = db_client()
    .users
    .clone_with_type::<Document>()
    .find_one(doc! {})
    .await
    .context("Failed to query database for users")?;
  Ok(any.is_none())
}

/// Whether the first account may sign up on the login page. Not when
/// the config names the admin, also while Core can't create that one
/// (eg. for a password which is too short): anybody could be first.
pub fn may_sign_up() -> bool {
  core_config().init_admin_username.is_none()
}

/// Whether the database holds an account, for the login page: it
/// offers to create the first one. Accounts are never deleted, so it
/// is only read at startup. Until that has shown there is none, there
/// may be one: a sign up would tell which names are taken.
static ANY_EXIST: AtomicBool = AtomicBool::new(true);

pub fn any_exist() -> bool {
  ANY_EXIST.load(Ordering::Relaxed)
}

/// The first account was created.
pub fn set_exist() {
  ANY_EXIST.store(true, Ordering::Relaxed);
}

/// At every start, once the init admin is created: notes whether there
/// is an account ([any_exist]), and logs what to do when there is none
/// yet, or none which can log in.
pub async fn check_on_startup() -> anyhow::Result<()> {
  let accounts: Vec<Account> = db_client()
    .users
    .clone_with_type::<Document>()
    .find(doc! {})
    .await
    .context("Failed to query database for users")?
    .map_ok(|user| Account::from_document(&user))
    .try_collect()
    .await
    .context("Failed to query database for users")?;
  // Before Core serves requests: no sign up can come in between.
  ANY_EXIST.store(!accounts.is_empty(), Ordering::Relaxed);
  if accounts.is_empty() && may_sign_up() {
    warn!(
      "There is no account yet: whoever opens the page first becomes the admin. Sign up there now. Or set 'init_admin_username' and 'init_admin_password' (KOMODO_INIT_ADMIN_USERNAME, KOMODO_INIT_ADMIN_PASSWORD) and restart Core, which then creates the admin itself"
    );
  }
  if let Some(advice) = no_log_in_advice(&who_can_log_in(&accounts)) {
    warn!("{advice}");
  }
  Ok(())
}

/// What to do when none of the accounts can log in.
fn no_log_in_advice(log_ins: &[LogIn]) -> Option<&'static str> {
  match log_ins.iter().max()? {
    LogIn::Yes => None,
    LogIn::NeedsPassword => Some(
      "Nobody can log in: no admin account has a password. Set one with 'core set-password <username>'",
    ),
    // No command enables an account or makes it an admin.
    LogIn::No => Some(
      "Nobody can log in: there is no enabled admin account. In the database, set 'enabled' and 'super_admin' to true on an account in the collection 'User' which isn't a service user. Then give it a password with 'core set-password <username>'",
    ),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const USER: Account = Account {
    enabled: true,
    super_admin: false,
    admin: false,
    machine: false,
    has_password: true,
  };
  const ADMIN: Account = Account {
    admin: true,
    ..USER
  };
  const SUPER: Account = Account {
    super_admin: true,
    ..ADMIN
  };

  #[test]
  fn super_admins_then_admins_log_in() {
    use LogIn::*;
    let off = |account| Account {
      enabled: false,
      ..account
    };
    let machine = |account| Account {
      machine: true,
      ..account
    };
    let external = |account| Account {
      has_password: false,
      ..account
    };
    for (accounts, expected) in [
      (vec![], vec![]),
      (vec![USER, ADMIN, SUPER, SUPER], vec![No, No, Yes, Yes]),
      (vec![USER, ADMIN, ADMIN], vec![No, Yes, Yes]),
      (vec![USER], vec![No]),
      // Neither counts as a super admin.
      (vec![off(SUPER), ADMIN], vec![No, Yes]),
      (vec![machine(SUPER), ADMIN], vec![No, Yes]),
      (vec![machine(ADMIN)], vec![No]),
      // This one does.
      (vec![external(SUPER), ADMIN], vec![NeedsPassword, No]),
      (vec![external(SUPER), SUPER], vec![NeedsPassword, Yes]),
      (vec![external(ADMIN)], vec![NeedsPassword]),
    ] {
      assert_eq!(who_can_log_in(&accounts), expected, "{accounts:?}");
    }
  }

  #[test]
  fn stored_users_are_read() {
    let read = |config: Document, linked: Document| {
      let account = Account::from_document(&doc! {
        "enabled": true,
        "admin": true,
        "config": config,
        "linked_logins": linked,
      });
      assert!(account.enabled && account.admin);
      assert!(!account.super_admin);
      (account.machine, account.has_password)
    };
    let local = |password: &str| doc! { "type": "Local", "data": { "password": password } };
    let external = doc! { "type": "External", "data": { "provider_id": "github" } };
    let linked = doc! { "Local": local("hash") };
    assert_eq!(read(local("hash"), doc! {}), (false, true));
    assert_eq!(read(local(""), doc! {}), (false, false));
    assert_eq!(read(external.clone(), doc! {}), (false, false));
    assert_eq!(read(external, linked), (false, true));
    for kind in ["Service", "Workload"] {
      let config = doc! { "type": kind, "data": {} };
      assert_eq!(read(config, doc! {}), (true, false));
    }
    let empty = Account::from_document(&doc! {});
    assert!(!empty.enabled && !empty.has_password);
  }

  #[test]
  fn the_advice_fits_why_nobody_can_log_in() {
    use LogIn::*;
    assert_eq!(no_log_in_advice(&[No, NeedsPassword, Yes]), None);
    // Neither the config's admin nor a sign up: each has its own log.
    assert_eq!(no_log_in_advice(&[]), None);
    let advice = no_log_in_advice(&[No, NeedsPassword]).unwrap();
    assert!(!advice.contains("super_admin"), "{advice}");
    let advice = no_log_in_advice(&[No, No]).unwrap();
    assert!(advice.contains("super_admin"), "{advice}");
    // Following it works.
    let fixed = Account {
      enabled: true,
      super_admin: true,
      has_password: true,
      ..Default::default()
    };
    assert_eq!(who_can_log_in(&[fixed]), [Yes]);
  }
}
