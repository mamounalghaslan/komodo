//! Which accounts can log in. Komodo has a single admin, while a
//! database from before 3.0 can hold any number of accounts.

use database::bson::Document;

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
    let config = user.get_document("config").ok();
    let kind = config
      .and_then(|config| config.get_str("type").ok())
      .unwrap_or_default();
    let login = if kind == "Local" {
      config
    } else {
      user
        .get_document("linked_logins")
        .and_then(|logins| logins.get_document("Local"))
        .ok()
    };
    let password = login
      .and_then(|login| login.get_document("data").ok())
      .and_then(|data| data.get_str("password").ok())
      .unwrap_or_default();
    Account {
      enabled: is("enabled"),
      super_admin: is("super_admin"),
      admin: is("admin"),
      machine: matches!(kind, "Service" | "Workload"),
      has_password: !password.is_empty(),
    }
  }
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

#[cfg(test)]
mod tests {
  use database::bson::doc;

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
}
