//! The environment variables which did something up to 2.4 and do
//! nothing now. An unknown variable is ignored without a word (there
//! are always some of other programs), so Core and the agent warn
//! about these at startup: a setup which relied on one should know.
//!
//! A variable goes here when its setting is removed, and leaves when
//! one of that name is read again.

use std::ffi::OsString;

/// Core's variables, and those of the `km` command, which is gone, by
/// the names they had in 2.4. Set under their new name (`TEGU_X`),
/// they are found too.
pub const CORE: &[&str] = &[
  "KOMODO_ACTION_DIRECTORY",
  "KOMODO_ACTION_LISTEN_ADDRESS",
  "KOMODO_AUTH_LOGIN_START_LIMIT",
  "KOMODO_AUTH_LOGIN_START_WINDOW_SECONDS",
  "KOMODO_AWS_ACCESS_KEY_ID",
  "KOMODO_AWS_SECRET_ACCESS_KEY",
  "KOMODO_CLI_CONFIG_KEYWORD",
  "KOMODO_CLI_CONFIG_KEYWORDS",
  "KOMODO_CLI_DATABASE_COPY_ADDRESS",
  "KOMODO_CLI_DATABASE_COPY_DB_NAME",
  "KOMODO_CLI_DATABASE_COPY_PASSWORD",
  "KOMODO_CLI_DATABASE_COPY_URI",
  "KOMODO_CLI_DATABASE_COPY_USERNAME",
  "KOMODO_CLI_DATABASE_TARGET_ADDRESS",
  "KOMODO_CLI_DATABASE_TARGET_DB_NAME",
  "KOMODO_CLI_DATABASE_TARGET_PASSWORD",
  "KOMODO_CLI_DATABASE_TARGET_URI",
  "KOMODO_CLI_DATABASE_TARGET_USERNAME",
  "KOMODO_CLI_DEBUG_STARTUP",
  "KOMODO_CLI_EXTEND_CONFIG_ARRAYS",
  "KOMODO_CLI_HOST",
  "KOMODO_CLI_KEY",
  "KOMODO_CLI_LOGGING_ANSI",
  "KOMODO_CLI_LOGGING_LEVEL",
  "KOMODO_CLI_LOGGING_OPENTELEMETRY_SCOPE_NAME",
  "KOMODO_CLI_LOGGING_OPENTELEMETRY_SERVICE_NAME",
  "KOMODO_CLI_LOGGING_OTLP_ENDPOINT",
  "KOMODO_CLI_LOGGING_PRETTY",
  "KOMODO_CLI_LOGGING_STDIO",
  "KOMODO_CLI_LOGGING_TIMESTAMPS",
  "KOMODO_CLI_MERGE_NESTED_CONFIG",
  "KOMODO_CLI_SECRET",
  "KOMODO_CLI_SIGNING_KEY",
  "KOMODO_CLI_TABLE_BORDERS",
  "KOMODO_DISABLE_CONFIRM_DIALOG",
  "KOMODO_DISABLE_INIT_RESOURCES",
  "KOMODO_DISABLE_LOCAL_USER_REGISTRATION",
  "KOMODO_DISABLE_NON_ADMIN_CREATE",
  "KOMODO_DISABLE_OIDC_USER_REGISTRATION",
  "KOMODO_DISABLE_USER_REGISTRATION",
  "KOMODO_ENABLE_FANCY_TOML",
  "KOMODO_ENABLE_NEW_USERS",
  "KOMODO_EXTRA_HOSTS",
  "KOMODO_GITHUB_OAUTH_CLIENT_ID",
  "KOMODO_GITHUB_OAUTH_CLIENT_SECRET",
  "KOMODO_GITHUB_OAUTH_ENABLED",
  "KOMODO_GITHUB_OAUTH_ID",
  "KOMODO_GITHUB_OAUTH_SECRET",
  "KOMODO_GOOGLE_OAUTH_CLIENT_ID",
  "KOMODO_GOOGLE_OAUTH_CLIENT_SECRET",
  "KOMODO_GOOGLE_OAUTH_ENABLED",
  "KOMODO_GOOGLE_OAUTH_ID",
  "KOMODO_GOOGLE_OAUTH_SECRET",
  "KOMODO_GOOGLE_OAUTH_TOKEN_EXCHANGE_AUDIENCES",
  "KOMODO_GOOGLE_OAUTH_TOKEN_EXCHANGE_ENABLED",
  "KOMODO_GOOGLE_OAUTH_TOKEN_EXCHANGE_MAX_TOKEN_AGE_SECS",
  "KOMODO_INIT_ADMIN_SIGNING_KEY",
  "KOMODO_INIT_ADMIN_SIGNING_KEY_CIDR_WHITELIST",
  "KOMODO_INIT_ADMIN_SIGNING_KEY_EXPIRES",
  "KOMODO_INIT_ADMIN_SIGNING_KEY_NAME",
  "KOMODO_LOCAL_AUTH",
  "KOMODO_OIDC_ADDITIONAL_AUDIENCES",
  "KOMODO_OIDC_ADDITIONAL_SCOPES",
  "KOMODO_OIDC_ADMIN_GROUPS",
  "KOMODO_OIDC_ALLOWED_GROUPS",
  "KOMODO_OIDC_AUTO_REDIRECT",
  "KOMODO_OIDC_CLIENT_ID",
  "KOMODO_OIDC_CLIENT_SECRET",
  "KOMODO_OIDC_ENABLED",
  "KOMODO_OIDC_GROUPS_CLAIM",
  "KOMODO_OIDC_PROVIDER",
  "KOMODO_OIDC_REDIRECT_HOST",
  "KOMODO_OIDC_TOKEN_EXCHANGE_AUDIENCES",
  "KOMODO_OIDC_TOKEN_EXCHANGE_ENABLED",
  "KOMODO_OIDC_TOKEN_EXCHANGE_MAX_TOKEN_AGE_SECS",
  "KOMODO_OIDC_USE_FULL_EMAIL",
  "KOMODO_REPO_DIRECTORY",
  "KOMODO_RESOURCE_POLL_INTERVAL",
  "KOMODO_SIGNED_REQUEST_POST_QUANTUM_SIGNATURES",
  "KOMODO_SIGNED_REQUEST_TIMESTAMP_TOLERANCE_MS",
  "KOMODO_SYNC_DIRECTORY",
  "KOMODO_TRANSPARENT_MODE",
  "KOMODO_UNHEALTHY_ALERT_DWELL",
  "KOMODO_WEBHOOK_BASE_URL",
  "KOMODO_WEBHOOK_SECRET",
];

/// The agent's variables.
pub const PERIPHERY: &[&str] = &[
  "PERIPHERY_BUILD_DIR",
  "PERIPHERY_DEFAULT_TERMINAL_COMMAND",
  "PERIPHERY_DISABLE_CONTAINER_EXEC",
  "PERIPHERY_DISABLE_CONTAINER_TERMINALS",
  "PERIPHERY_DISABLE_TERMINALS",
  "PERIPHERY_LEGACY_COMPOSE_CLI",
  "PERIPHERY_REPO_DIR",
  "PERIPHERY_STACK_DIR",
];

/// The warning about the variables of `vars` which are in `removed`
/// ([CORE], [PERIPHERY]), or in it with `_FILE` behind the name. It
/// names them, never a value. None when none is set: a blank one, or
/// one with nothing but commas, counts as not set.
pub fn warning(
  removed: &[&str],
  vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Option<String> {
  let mut names = vars
    .into_iter()
    .filter(|(_, value)| {
      !value
        .to_string_lossy()
        .chars()
        .all(|c| c.is_whitespace() || c == ',')
    })
    .filter_map(|(name, _)| {
      let name = name.into_string().ok()?;
      let upper = name.to_ascii_uppercase();
      // Written over by someone who renamed all of them.
      let upper = match upper.strip_prefix("TEGU_") {
        // The prefixes, as in bin/core/src/config/env.rs.
        Some(rest) => format!("KOMODO_{rest}"),
        None => upper,
      };
      let without_file =
        upper.strip_suffix("_FILE").unwrap_or(&upper);
      (removed.contains(&upper.as_str())
        || removed.contains(&without_file))
      .then_some(name)
    })
    .collect::<Vec<_>>();
  if names.is_empty() {
    return None;
  }
  names.sort();
  Some(format!(
    "Set in the environment, but no longer settings in v3, so without effect: {}",
    names.join(", ")
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn warn(removed: &[&str], vars: &[(&str, &str)]) -> Option<String> {
    warning(
      removed,
      vars.iter().map(|(name, value)| (name.into(), value.into())),
    )
  }

  #[test]
  fn removed_variables_are_named_without_their_values() {
    let warning = warn(
      CORE,
      &[
        ("KOMODO_WEBHOOK_SECRET", "hunter2"),
        ("KOMODO_OIDC_CLIENT_SECRET_FILE", "/run/secrets/hunter2"),
        ("komodo_oidc_enabled", "false"),
        ("TEGU_TRANSPARENT_MODE", "true"),
        ("TEGU_WEBHOOK_SECRET_FILE", "/run/secrets/hunter2"),
        ("TEGU_HOST", "https://tegu.example"),
        ("KOMODO_HOST", "https://komodo.example"),
        ("KOMODO_HSOT", "https://komodo.example"),
        ("PERIPHERY_REPO_DIR", "/repos"),
      ],
    )
    .unwrap();
    assert!(
      warning.ends_with(
        ": KOMODO_OIDC_CLIENT_SECRET_FILE, KOMODO_WEBHOOK_SECRET, TEGU_TRANSPARENT_MODE, TEGU_WEBHOOK_SECRET_FILE, komodo_oidc_enabled"
      ),
      "{warning}"
    );
    assert!(!warning.contains("hunter2"), "{warning}");
    let warning =
      warn(PERIPHERY, &[("PERIPHERY_REPO_DIR", "/repos")]).unwrap();
    assert!(warning.ends_with(": PERIPHERY_REPO_DIR"), "{warning}");
  }

  /// A compose file passes `KOMODO_OIDC_ENABLED=` for a variable of
  /// its env file which isn't there.
  #[test]
  fn blank_and_other_variables_are_not_warned_about() {
    let vars = [
      ("KOMODO_OIDC_ENABLED", ""),
      ("KOMODO_OIDC_ADMIN_GROUPS", " , "),
      ("KOMODO_HOST", "https://komodo.example"),
      ("PATH", "/bin"),
    ];
    assert_eq!(warn(CORE, &vars), None);
  }
}
