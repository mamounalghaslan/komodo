//! Core's environment, read as the last config source by
//! mogh_config's [EnvSource]: each variable of [core_env_source]
//! overrides one config field, whatever the config files hold. See
//! [EnvSource] for the rules every variable follows: names in any
//! case, `<NAME>_FILE` holding the value in a file (eg. a docker
//! secret), blank meaning unset, the older names still read (with a
//! warning when the current name is set too), errors naming the
//! variable and never its value.
//!
//! The names started with `KOMODO_` up to 2.4. Those still work, see
//! [rename_old_variables].

use std::ffi::{OsStr, OsString};

use anyhow::anyhow;
use mogh_config::{EnvSource, FILE_SUFFIX};
use tegu_client::entities::config::core::CoreConfig;
use zeroize::Zeroizing;

/// What the names of Core's variables start with.
pub(super) const PREFIX: &str = "TEGU_";

/// What they started with up to 2.4, when Core was Komodo's. An
/// install which upgrades keeps its environment as it is, so these
/// names keep working ([rename_old_variables]).
const OLD_PREFIX: &str = "KOMODO_";

/// The older names of variables, still read: `(older, current)`.
/// With both set, the current one is used and the older one ignored
/// with a warning.
pub(super) const ALIASES: [(&str, &str); 10] = [
  ("TEGU_PERIPHERY_PUBLIC_KEY", "TEGU_PERIPHERY_PUBLIC_KEYS"),
  ("TEGU_FIRST_SERVER", "TEGU_FIRST_SERVER_ADDRESS"),
  ("TEGU_MONGO_URI", "TEGU_DATABASE_URI"),
  ("TEGU_MONGO_ADDRESS", "TEGU_DATABASE_ADDRESS"),
  ("TEGU_MONGO_USERNAME", "TEGU_DATABASE_USERNAME"),
  ("TEGU_MONGO_PASSWORD", "TEGU_DATABASE_PASSWORD"),
  ("TEGU_MONGO_APP_NAME", "TEGU_DATABASE_APP_NAME"),
  ("TEGU_MONGO_DB_NAME", "TEGU_DATABASE_DB_NAME"),
  // The older names of the backup settings.
  ("TEGU_CLI_BACKUPS_FOLDER", "TEGU_BACKUPS_FOLDER"),
  ("TEGU_CLI_MAX_BACKUPS", "TEGU_MAX_BACKUPS"),
];

/// The config fields the config type also takes under another key
/// (`#[serde(alias)]`), which a config file may use: `(field, key)`.
/// The file's value moves to the field's own key before the
/// variables are set, so they set one field of it.
const KEY_ALIASES: [(&str, &str); 3] = [
  ("database", "mongo"),
  ("first_server_address", "first_server"),
  ("periphery_public_keys", "periphery_public_key"),
];

/// The variables whose `_FILE` names a key file, see [core_env_source].
const KEY_FILES: [&str; 3] = [
  "TEGU_ENCRYPTION_KEY",
  "TEGU_LAST_ENCRYPTION_KEY",
  "TEGU_PRIVATE_KEY",
];

/// The variables which mean something when blank, see
/// [core_env_source].
const CAN_BE_EMPTY: [&str; 5] = [
  "TEGU_X_CONTENT_TYPE_OPTIONS",
  "TEGU_X_FRAME_OPTIONS",
  "TEGU_X_XSS_PROTECTION",
  "TEGU_REFERRER_POLICY",
  "TEGU_CONTENT_SECURITY_POLICY",
];

/// The settings which name the database. Nobody can tell which of two
/// is meant, see [refuse_two_databases].
const DATABASE_NAMES: [&str; 3] = [
  "TEGU_DATABASE_DB_NAME",
  "TEGU_DATABASE_ADDRESS",
  "TEGU_DATABASE_URI",
];

/// The variable of the config loading which means something when blank
/// (no config files), see [super::loader_env].
const CONFIG_PATHS: &str = "TEGU_CONFIG_PATHS";

/// The variables of `km` which [super::km_file] reads itself: `(name,
/// setting)`. `km` took none of them from a `_FILE`.
const KM_SETTINGS: [(&str, &str); 3] = [
  ("TEGU_CLI_CONFIG_PATHS", "TEGU_CLI_CONFIG_PATHS"),
  ("TEGU_CLI_CONFIG_PATH", "TEGU_CLI_CONFIG_PATHS"),
  ("TEGU_CLI_DEFAULT_PROFILE", "TEGU_CLI_DEFAULT_PROFILE"),
];

/// Core's environment variables, see the module docs. The table is
/// derived from the config type: every leaf of `CoreConfig::default()`
/// (as it serializes, so a field added to the config gets its
/// variable with it), named `TEGU_` and its path uppercased. The
/// older names and the keys a field is also read under are listed here,
/// as the type doesn't carry them.
pub(super) fn core_env_source() -> EnvSource {
  let env = EnvSource::new(PREFIX)
    .fields_of(&CoreConfig::default())
    // Empty in the default, which `DatabaseConfig` leaves out as
    // it serializes (it serializes elsewhere too, the skips stay).
    .fields([
      "database.uri",
      "database.username",
      "database.password",
    ]);
  let env = ALIASES
    .into_iter()
    .fold(env, |env, (older, current)| env.alias(older, current));
  KEY_ALIASES
    .into_iter()
    .fold(env, |env, (path, key)| env.key_alias(path, key))
    // Compose files and container platforms set `TZ`, also for the
    // other programs of the container: read when TEGU_TIMEZONE
    // isn't set, without a warning when both are.
    .fallback("TZ", "TEGU_TIMEZONE")
    // The key files Core reads itself, and creates when there is
    // none (or rotates the key in): the field gets `file:<path>`, as
    // mogh_pki's / the encryption key's `file:` spec.
    .file_spec(KEY_FILES)
    // A security header is left out when empty, which these
    // variables must be able to say.
    .allow_empty(CAN_BE_EMPTY)
}

/// Turns the old names of variables (`KOMODO_X`) into the new ones
/// (`TEGU_X`). Runs before anything reads the environment, so the
/// table above, the variables of the config loading, the older names
/// and the settings of `km` only know the new ones. Variables of other
/// programs stay as they are.
///
/// A setting with a value under both names (two different ones of the
/// [DATABASE_NAMES] are refused before) keeps the new one, also
/// when one of the two is given as a file (`X_FILE`) or by an even
/// older name ([ALIASES]). [EnvSource] alone would prefer the file, or
/// call the setting set twice. The second part of the result are the
/// names of Core's settings ignored for that, as they were set. Blank is no value, as
/// everywhere, so it doesn't hide the value under the other name.
pub(super) fn rename_old_variables(
  vars: Vec<(OsString, OsString)>,
) -> (Vec<(OsString, OsString)>, Vec<String>) {
  let names = read_names(&vars);
  let mut renamed = Vec::with_capacity(vars.len());
  let mut ignored = Vec::new();
  for ((name, value), read) in vars.iter().zip(&names) {
    let name = match read {
      None => name.clone(),
      Some(read) if read.old => {
        if has_value(&vars, &names, &read.setting, false) {
          if read.known && read.is_value(value) {
            ignored.push(name.to_string_lossy().into_owned());
          }
          continue;
        }
        OsString::from(&read.new_name)
      }
      Some(read) => {
        // Without a value (blank, or a file holding nothing) it gives
        // way to the old name, or the two would be one name set twice.
        // Also when that is another file holding nothing.
        let same_name = || {
          vars.iter().zip(&names).any(|((_, value), other)| {
            other.as_ref().is_some_and(|other| {
              other.old
                && other.new_name == read.new_name
                && other.is_set(value)
            })
          })
        };
        if !has_value(&vars, &names, &read.setting, false)
          && (same_name()
            || has_value(&vars, &names, &read.setting, true))
        {
          continue;
        }
        name.clone()
      }
    };
    renamed.push((name, value.clone()));
  }
  (renamed, ignored)
}

/// Refuses (stops Core at startup) an old name which is set in two
/// spellings (`KOMODO_X`, `komodo_x`). [EnvSource] would, as in 2.4,
/// but by the new name, which is nowhere in the admin's files.
pub(super) fn refuse_old_name_set_twice(
  vars: &[(OsString, OsString)],
) -> anyhow::Result<()> {
  let names = read_names(vars);
  let set = vars
    .iter()
    .zip(&names)
    .filter_map(|((name, value), read)| {
      let read = read.as_ref()?;
      (read.old && read.known && !read.of_km && read.is_set(value))
        .then_some((name, read))
    })
    .collect::<Vec<_>>();
  for (index, (name, read)) in set.iter().enumerate() {
    let twice = set[index + 1..]
      .iter()
      .find(|(_, other)| other.new_name == read.new_name);
    if let Some((other, _)) = twice
      && !has_value(vars, &names, &read.setting, false)
    {
      return Err(anyhow!(
        "Environment variable {} is set twice, also as {}: remove one",
        name.to_string_lossy(),
        other.to_string_lossy(),
      ));
    }
  }
  Ok(())
}

/// Refuses (stops Core, and its commands) two different values under an
/// old and a new name for one of the [DATABASE_NAMES]. With the new one
/// counting, a line left over from an earlier upgrade or restore would
/// quietly open another database. The error never holds the values: an
/// address or uri can hold a password.
pub(super) fn refuse_two_databases(
  vars: &[(OsString, OsString)],
) -> anyhow::Result<()> {
  let names = read_names(vars);
  let set = |old: bool| {
    vars.iter().zip(&names).filter_map(
      move |((name, value), read)| {
        let read = read.as_ref()?;
        (read.old == old
          && DATABASE_NAMES.contains(&read.setting.as_str())
          && read.is_value(value))
        .then_some((name, value, read))
      },
    )
  };
  for (old_name, old_value, old) in set(true) {
    for (name, value, new) in set(false) {
      if old.setting != new.setting {
        continue;
      }
      // A file which can't be read may hold anything.
      let same = old
        .value(old_value)
        .is_some_and(|old| new.value(value) == Some(old));
      if !same {
        return Err(anyhow!(
          "{} and {} are the old and the new name of one setting, and have different values. They may name two different databases, so Core opens neither: delete the line which doesn't belong",
          old_name.to_string_lossy(),
          name.to_string_lossy(),
        ));
      }
    }
  }
  Ok(())
}

/// What each of `vars` sets, if its name is one of Core's.
fn read_names(
  vars: &[(OsString, OsString)],
) -> Vec<Option<CoreVariable>> {
  let settings = Settings::new();
  vars.iter().map(|(name, _)| settings.read(name)).collect()
}

/// Whether `setting` has a value under its old or its new name, with
/// `names` read from `vars` ([read_names]).
fn has_value(
  vars: &[(OsString, OsString)],
  names: &[Option<CoreVariable>],
  setting: &str,
  old: bool,
) -> bool {
  vars.iter().zip(names).any(|((_, value), read)| {
    read.as_ref().is_some_and(|read| {
      read.old == old
        && read.setting == setting
        && read.is_value(value)
    })
  })
}

/// Whether `vars` sets something Core reads by its old name.
pub(super) fn old_names_in_use(
  vars: &[(OsString, OsString)],
) -> bool {
  let settings = Settings::new();
  vars.iter().any(|(name, value)| {
    !is_blank(&value.to_string_lossy())
      && settings
        .read(name)
        .is_some_and(|read| read.old && read.known)
  })
}

/// The settings Core reads from the environment, to tell which one a
/// variable sets.
struct Settings {
  /// The variables of [core_env_source] and of the config loading.
  names: Vec<String>,
  /// `(older, current)`, see [ALIASES].
  aliases: Vec<(String, String)>,
}

/// A variable with the prefix of Core, the old or the new one.
struct CoreVariable {
  old: bool,
  /// Its name with the new prefix.
  new_name: String,
  /// The variable of the setting: `new_name` without `_FILE`, and the
  /// current name for an older one.
  setting: String,
  /// Core reads the setting (it is no removed one, nor none at all).
  known: bool,
  /// One of [KM_SETTINGS].
  of_km: bool,
  /// Names a file which holds the value.
  file: bool,
}

impl Settings {
  fn new() -> Settings {
    let loader = super::loader_env();
    // An error here is a mistake in the tables, which reading them
    // tells right after this.
    let mut names = core_env_source().names().unwrap_or_default();
    names.extend(loader.names().unwrap_or_default());
    let aliases = ALIASES
      .iter()
      .map(|(older, current)| {
        (older.to_string(), current.to_string())
      })
      // `CONFIG_PATH` for `CONFIG_PATHS`, and the keywords.
      .chain(
        loader
          .alias_names()
          .into_iter()
          .map(|name| (name.clone(), format!("{name}S"))),
      )
      .collect();
    Settings { names, aliases }
  }

  fn read(&self, name: &OsStr) -> Option<CoreVariable> {
    let name = name.to_str()?.to_ascii_uppercase();
    let (old, rest) = match name.strip_prefix(OLD_PREFIX) {
      Some(rest) => (true, rest),
      None => (false, name.strip_prefix(PREFIX)?),
    };
    let new_name = format!("{PREFIX}{rest}");
    let km_setting = |name: &str| {
      KM_SETTINGS.iter().find(|(of_km, _)| *of_km == name)
    };
    if let Some((_, setting)) = km_setting(&new_name) {
      return Some(CoreVariable {
        old,
        new_name,
        setting: setting.to_string(),
        known: true,
        of_km: true,
        file: false,
      });
    }
    // A name of its own may end in `_FILE` (`TEGU_SSL_KEY_FILE`).
    let (setting, file) = match (
      self.current(&new_name),
      new_name.strip_suffix(FILE_SUFFIX),
    ) {
      (Some(setting), _) => (setting, false),
      (None, Some(name)) if km_setting(name).is_none() => {
        (self.current(name).unwrap_or(name), true)
      }
      (None, _) => (new_name.as_str(), false),
    };
    let setting = setting.to_string();
    Some(CoreVariable {
      old,
      new_name,
      known: self.names.contains(&setting),
      of_km: false,
      setting,
      file,
    })
  }

  /// The name `name` is read as, if Core reads it.
  fn current(&self, name: &str) -> Option<&str> {
    let older = self
      .aliases
      .iter()
      .find(|(older, _)| older == name)
      .map(|(_, current)| current);
    older
      .or_else(|| self.names.iter().find(|known| *known == name))
      .map(String::as_str)
  }
}

impl CoreVariable {
  /// Whether [EnvSource] takes the variable for set, before it looks
  /// into a file.
  fn is_set(&self, value: &OsStr) -> bool {
    !is_blank(&value.to_string_lossy())
      || (self.can_be_empty() && !self.file)
  }

  fn can_be_empty(&self) -> bool {
    CAN_BE_EMPTY.contains(&self.setting.as_str())
      || self.setting == CONFIG_PATHS
  }

  /// The value itself, as [EnvSource] reads it. None for a file which
  /// can't be read.
  fn value(&self, value: &OsStr) -> Option<String> {
    if !self.file {
      return Some(value.to_string_lossy().into_owned());
    }
    let contents = std::fs::read_to_string(value).ok()?;
    Some(contents.trim().to_string())
  }

  /// Whether `value` is one, by the rules of [EnvSource]: blank is
  /// none, and neither is a file holding nothing, unless the setting
  /// can be empty. A file which can't be read counts, for the error
  /// which names it.
  fn is_value(&self, value: &OsStr) -> bool {
    if !self.is_set(value) {
      return false;
    }
    // A key file may be missing or empty: Core reads it itself.
    let holds_the_value =
      self.file && !KEY_FILES.contains(&self.setting.as_str());
    self.can_be_empty()
      || !holds_the_value
      || !std::fs::read_to_string(value)
        .is_ok_and(|contents| is_blank(&contents))
  }
}

/// Nothing but whitespace and commas, which [EnvSource] takes for
/// unset.
fn is_blank(value: &str) -> bool {
  value.chars().all(|c| c.is_whitespace() || c == ',')
}

/// Refuses (stops Core at startup) `TEGU_PRIVATE_KEY_FILE`
/// naming an existing key file which holds a raw private key shorter
/// than 32 bytes, once the one line break after it is removed
/// (D-X2). Before 2.4 the variable held the key: its value was
/// trimmed and zero padded into one. 2.4 refuses a key that short
/// given inline, and as a key file (what the variable names now)
/// mogh_pki would load it silently: as another key (a line break
/// left in is a key byte), or as the guessable key it was. PEM and
/// base64 DER files are longer, a file of exactly 32 raw bytes (with
/// or without one line break) is the key, a missing file is created
/// with a new key, a file which can't be read or holds nothing is
/// left to the key loading, which names it. The error names the
/// variable and the file, never the value.
pub(super) fn refuse_short_raw_key_file(
  vars: &[(OsString, OsString)],
) -> anyhow::Result<()> {
  for (name, value) in vars {
    let Some(name) = name.to_str() else {
      continue;
    };
    if !name.eq_ignore_ascii_case("TEGU_PRIVATE_KEY_FILE") {
      continue;
    }
    let path = value.to_string_lossy();
    let path = path.trim();
    if path.is_empty() {
      continue;
    }
    let Ok(contents) = std::fs::read(path) else {
      continue;
    };
    let contents = Zeroizing::new(contents);
    let key = contents
      .strip_suffix(b"\r\n")
      .or_else(|| contents.strip_suffix(b"\n"))
      .unwrap_or(&contents);
    if !key.iter().all(u8::is_ascii_whitespace) && key.len() < 32 {
      return Err(anyhow!(
        "{name} names the key file {path:?}, which holds a raw private key shorter than 32 bytes. \
        A private key must be pkcs8 encoded (pem, or base64 der) or exactly 32 raw bytes: a shorter raw \
        value would be used as the key itself, which anybody can find from the public key. Before v2.4 the \
        variable held the key, trimmed and zero padded. Generate a key (`periphery key gen`) and write it to the file."
      ));
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use std::{ffi::OsString, path::Path};

  use tegu_client::entities::{
    Timelength,
    config::{core::CoreConfig, removed},
    logger::{LogLevel, StdioLogMode},
  };

  use super::{
    super::{load_core_config, loader_env, read_old_secrets},
    ALIASES, KEY_FILES, OLD_PREFIX, PREFIX, core_env_source,
    old_names_in_use, rename_old_variables,
  };

  /// A temporary directory, removed on drop.
  struct TestDir(std::path::PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "tegu_core_env_test_{}_{name}",
        std::process::id()
      ));
      let _ = std::fs::remove_dir_all(&path);
      std::fs::create_dir_all(&path).unwrap();
      TestDir(path)
    }

    fn write(&self, file: &str, contents: &str) -> String {
      let path = self.0.join(file);
      std::fs::write(&path, contents).unwrap();
      path.display().to_string()
    }
  }

  impl Drop for TestDir {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.0);
    }
  }

  /// Loads the config as Core does, with `vars` as its whole
  /// environment. Without config paths of its own (under the new name
  /// or the old one), no config file is read (not even a `/config` of
  /// the test host).
  fn load(vars: &[(&str, &str)]) -> anyhow::Result<CoreConfig> {
    let mut env = vars
      .iter()
      .map(|(name, value)| {
        (OsString::from(name), OsString::from(value))
      })
      .collect::<Vec<_>>();
    if !vars.iter().any(|(name, _)| name.contains("_CONFIG_PATH")) {
      env.push(("TEGU_CONFIG_PATHS".into(), "".into()));
    }
    load_core_config(env).map(|(config, ..)| config)
  }

  fn os_vars(vars: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    vars
      .iter()
      .map(|(name, value)| (name.into(), value.into()))
      .collect()
  }

  /// `name` as 2.4 had it.
  fn old_name(name: &str) -> String {
    name.replacen(PREFIX, OLD_PREFIX, 1)
  }

  /// A variable, a value of it, and whether the config holds it.
  struct Row {
    var: &'static str,
    value: &'static str,
    check: fn(&CoreConfig) -> bool,
  }

  macro_rules! rows {
    ($($var:literal = $value:literal => $check:expr;)*) => {
      &[$(Row { var: $var, value: $value, check: $check },)*]
    };
  }

  /// Every variable Core reads. Up to 2.4 each had `KOMODO_` in place
  /// of `TEGU_`, and keeps working under that name.
  const ROWS: &[Row] = rows! {
    "TEGU_TITLE" = "Env Title" => |c| c.title == "Env Title";
    "TEGU_HOST" = "https://tegu.env.example" => |c| c.host == "https://tegu.env.example";
    "TEGU_PORT" = "9999" => |c| c.port == 9999;
    "TEGU_BIND_IP" = "127.0.0.2" => |c| c.bind_ip == "127.0.0.2";
    "TEGU_TRUSTED_PROXIES" = "10.0.0.1, private" => |c| c.trusted_proxies == ["10.0.0.1", "private"];
    "TEGU_PRIVATE_KEY" = "file:/env/core.key" => |c| c.private_key == "file:/env/core.key";
    "TEGU_ENCRYPTION_KEY" = "file:/env/encryption.key" => |c| c.encryption_key == "file:/env/encryption.key";
    "TEGU_LAST_ENCRYPTION_KEY" = "file:/env/encryption.old.key" => |c| c.last_encryption_key.as_deref() == Some("file:/env/encryption.old.key");
    "TEGU_PERIPHERY_PUBLIC_KEYS" = "file:/a.pub, file:/b.pub" => |c| c.periphery_public_keys.as_ref().is_some_and(|keys| keys == &["file:/a.pub", "file:/b.pub"]);
    "TEGU_TIMEZONE" = "America/New_York" => |c| c.timezone == "America/New_York";
    "TEGU_FIRST_SERVER_NAME" = "Env Server" => |c| c.first_server_name.as_deref() == Some("Env Server");
    "TEGU_FIRST_SERVER_ADDRESS" = "wss://periphery:8120" => |c| c.first_server_address.as_deref() == Some("wss://periphery:8120");
    "TEGU_JWT_SECRET" = "env-jwt-secret" => |c| c.jwt_secret == "env-jwt-secret";
    "TEGU_JWT_TTL" = "3-day" => |c| c.jwt_ttl == Timelength::ThreeDays;
    "TEGU_REAUTHENTICATION_WINDOW_SECONDS" = "60" => |c| c.reauthentication_window_seconds == 60;
    "TEGU_KEEP_LOGIN_RECORDS_FOR_DAYS" = "7" => |c| c.keep_login_records_for_days == 7;
    "TEGU_MONITORING_INTERVAL" = "30-sec" => |c| c.monitoring_interval == Timelength::ThirtySeconds;
    "TEGU_KEEP_STATS_FOR_DAYS" = "3" => |c| c.keep_stats_for_days == 3;
    "TEGU_KEEP_ALERTS_FOR_DAYS" = "4" => |c| c.keep_alerts_for_days == 4;
    "TEGU_KEEP_UPDATES_FOR_DAYS" = "5" => |c| c.keep_updates_for_days == 5;
    "TEGU_BACKUPS_FOLDER" = "/env/backups" => |c| c.backups_folder == Path::new("/env/backups");
    "TEGU_MAX_BACKUPS" = "6" => |c| c.max_backups == 6;
    "TEGU_DEFAULT_PAGINATION_LIMIT" = "25" => |c| c.default_pagination_limit == 25;
    "TEGU_UI_WRITE_DISABLED" = "true" => |c| c.ui_write_disabled;
    "TEGU_LOCK_LOGIN_CREDENTIALS_FOR" = "demo, admin" => |c| c.lock_login_credentials_for == ["demo", "admin"];
    "TEGU_DISABLE_WEBSOCKET_RECONNECT" = "true" => |c| c.disable_websocket_reconnect;
    "TEGU_MIN_PASSWORD_LENGTH" = "12" => |c| c.min_password_length == 12;
    "TEGU_INIT_ADMIN_USERNAME" = "env-admin" => |c| c.init_admin_username.as_deref() == Some("env-admin");
    "TEGU_INIT_ADMIN_PASSWORD" = "env-admin-password" => |c| c.init_admin_password == "env-admin-password";
    "TEGU_AUTH_RATE_LIMIT_DISABLED" = "true" => |c| c.auth_rate_limit_disabled;
    "TEGU_AUTH_RATE_LIMIT_MAX_ATTEMPTS" = "9" => |c| c.auth_rate_limit_max_attempts == 9;
    "TEGU_AUTH_RATE_LIMIT_WINDOW_SECONDS" = "45" => |c| c.auth_rate_limit_window_seconds == 45;
    "TEGU_CORS_ALLOWED_ORIGINS" = "https://a.example, https://b.example" => |c| c.cors_allowed_origins == ["https://a.example", "https://b.example"];
    "TEGU_CORS_ALLOW_CREDENTIALS" = "true" => |c| c.cors_allow_credentials;
    "TEGU_SESSION_ALLOW_CROSS_SITE" = "true" => |c| c.session_allow_cross_site;
    "TEGU_MAX_SESSIONS" = "2000" => |c| c.max_sessions == 2000;
    "TEGU_HTTP_HEADER_READ_TIMEOUT_SECONDS" = "0" => |c| c.http_header_read_timeout_seconds == 0;
    "TEGU_X_CONTENT_TYPE_OPTIONS" = "nosniff, other" => |c| c.x_content_type_options == "nosniff, other";
    "TEGU_X_FRAME_OPTIONS" = "SAMEORIGIN" => |c| c.x_frame_options == "SAMEORIGIN";
    "TEGU_X_XSS_PROTECTION" = "1; mode=block" => |c| c.x_xss_protection == "1; mode=block";
    "TEGU_REFERRER_POLICY" = "no-referrer" => |c| c.referrer_policy == "no-referrer";
    "TEGU_CONTENT_SECURITY_POLICY" = "default-src 'self'" => |c| c.content_security_policy == "default-src 'self'";
    "TEGU_DATABASE_URI" = "mongodb://env:27017" => |c| c.database.uri == "mongodb://env:27017";
    "TEGU_DATABASE_ADDRESS" = "mongo.env:27017" => |c| c.database.address == "mongo.env:27017";
    "TEGU_DATABASE_USERNAME" = "env-user" => |c| c.database.username == "env-user";
    "TEGU_DATABASE_PASSWORD" = "env-password" => |c| c.database.password == "env-password";
    "TEGU_DATABASE_APP_NAME" = "env_app" => |c| c.database.app_name == "env_app";
    "TEGU_DATABASE_DB_NAME" = "env_db" => |c| c.database.db_name == "env_db";
    "TEGU_LOGGING_LEVEL" = "debug" => |c| c.logging.level == LogLevel::Debug;
    "TEGU_LOGGING_STDIO" = "json" => |c| c.logging.stdio == StdioLogMode::Json;
    "TEGU_LOGGING_PRETTY" = "true" => |c| c.logging.pretty;
    "TEGU_LOGGING_LOCATION" = "true" => |c| c.logging.location;
    "TEGU_LOGGING_ANSI" = "false" => |c| !c.logging.ansi;
    "TEGU_LOGGING_TIMESTAMPS" = "false" => |c| !c.logging.timestamps;
    "TEGU_LOGGING_OTLP_ENDPOINT" = "http://otel:4318" => |c| c.logging.otlp_endpoint == "http://otel:4318";
    "TEGU_LOGGING_OPENTELEMETRY_SERVICE_NAME" = "env-service" => |c| c.logging.opentelemetry_service_name == "env-service";
    "TEGU_LOGGING_OPENTELEMETRY_SCOPE_NAME" = "env-scope" => |c| c.logging.opentelemetry_scope_name == "env-scope";
    "TEGU_PRETTY_STARTUP_CONFIG" = "true" => |c| c.pretty_startup_config;
    "TEGU_UNSAFE_UNSANITIZED_STARTUP_CONFIG" = "true" => |c| c.unsafe_unsanitized_startup_config;
    "TEGU_INTERNET_INTERFACE" = "eth1" => |c| c.internet_interface == "eth1";
    "TEGU_SSL_ENABLED" = "true" => |c| c.ssl_enabled;
    "TEGU_SSL_KEY_FILE" = "/env/ssl/key.pem" => |c| c.ssl_key_file == "/env/ssl/key.pem";
    "TEGU_SSL_CERT_FILE" = "/env/ssl/cert.pem" => |c| c.ssl_cert_file == "/env/ssl/cert.pem";
    "TEGU_UI_PATH" = "/env/ui" => |c| c.ui_path == "/env/ui";
    "TEGU_UI_INDEX_FORCE_NO_CACHE" = "true" => |c| c.ui_index_force_no_cache;
  };

  /// The older names, still read, and `TZ` (when TEGU_TIMEZONE
  /// isn't set).
  const OLD_NAME_ROWS: &[Row] = rows! {
    "TEGU_PERIPHERY_PUBLIC_KEY" = "file:/a.pub" => |c| c.periphery_public_keys.as_ref().is_some_and(|keys| keys == &["file:/a.pub"]);
    "TEGU_FIRST_SERVER" = "wss://periphery:8120" => |c| c.first_server_address.as_deref() == Some("wss://periphery:8120");
    "TEGU_MONGO_URI" = "mongodb://old:27017" => |c| c.database.uri == "mongodb://old:27017";
    "TEGU_MONGO_ADDRESS" = "mongo.old:27017" => |c| c.database.address == "mongo.old:27017";
    "TEGU_MONGO_USERNAME" = "old-user" => |c| c.database.username == "old-user";
    "TEGU_MONGO_PASSWORD" = "old-password" => |c| c.database.password == "old-password";
    "TEGU_MONGO_APP_NAME" = "old_app" => |c| c.database.app_name == "old_app";
    "TEGU_MONGO_DB_NAME" = "old_db" => |c| c.database.db_name == "old_db";
    "TEGU_CLI_BACKUPS_FOLDER" = "/old/backups" => |c| c.backups_folder == Path::new("/old/backups");
    "TEGU_CLI_MAX_BACKUPS" = "8" => |c| c.max_backups == 8;
    "TZ" = "Europe/Berlin" => |c| c.timezone == "Europe/Berlin";
  };

  /// Under the name of the row and under the one it had in 2.4, as
  /// itself and as a file.
  fn check_rows(rows: &[Row], dir: &TestDir) {
    let names = rows.iter().flat_map(|row| {
      [(String::from(row.var), row), (old_name(row.var), row)]
    });
    for (index, (var, row)) in names.enumerate() {
      let Row { value, check, .. } = row;
      let config = load(&[(&var, value)])
        .unwrap_or_else(|e| panic!("{var} | {e:#}"));
      assert!(check(&config), "{var}={value}");
      // Every variable can be given as a file (a docker secret),
      // but TZ, which belongs to other programs.
      if var == "TZ" || KEY_FILES.contains(&row.var) {
        continue;
      }
      let path = dir.write(&format!("{var}.{index}"), value);
      let file_var = format!("{var}_FILE");
      let config = load(&[(&file_var, &path)])
        .unwrap_or_else(|e| panic!("{file_var} | {e:#}"));
      assert!(check(&config), "{file_var} holding {value}");
    }
  }

  #[test]
  fn every_variable_sets_its_field_also_from_a_file() {
    check_rows(ROWS, &TestDir::new("rows"));
  }

  #[test]
  fn the_old_variable_names_still_set_their_field() {
    check_rows(OLD_NAME_ROWS, &TestDir::new("old_names"));
    // With both names set, the current one wins (and the old one is
    // ignored with a warning).
    let config = load(&[
      ("TEGU_DATABASE_ADDRESS", "current:27017"),
      ("TEGU_MONGO_ADDRESS", "old:27017"),
      ("TEGU_TIMEZONE", "America/New_York"),
      ("TZ", "Etc/UTC"),
    ])
    .unwrap();
    assert_eq!(config.database.address, "current:27017");
    assert_eq!(config.timezone, "America/New_York");
  }

  /// The backup settings had other names before Core took the
  /// backup: an install which set them keeps its folder and count.
  #[test]
  fn old_cli_backup_variables_still_work() {
    let config = load(&[
      ("KOMODO_CLI_BACKUPS_FOLDER", "/x"),
      ("KOMODO_CLI_MAX_BACKUPS", "3"),
    ])
    .unwrap();
    assert_eq!(config.backups_folder, Path::new("/x"));
    assert_eq!(config.max_backups, 3);
    // With both names set, the new one wins.
    let config = load(&[
      ("KOMODO_CLI_BACKUPS_FOLDER", "/x"),
      ("TEGU_BACKUPS_FOLDER", "/y"),
      ("KOMODO_CLI_MAX_BACKUPS", "3"),
      ("KOMODO_MAX_BACKUPS", "5"),
    ])
    .unwrap();
    assert_eq!(config.backups_folder, Path::new("/y"));
    assert_eq!(config.max_backups, 5);
  }

  /// What an `.env` of 2.4 sets counts exactly as before, with nothing
  /// under a new name: values, secrets in files, the key files Core
  /// reads itself, the oldest names, names in lower case.
  #[test]
  fn an_environment_of_2_4_gives_the_same_config() {
    let dir = TestDir::new("env_2_4");
    let secret = "a-secret-of-more-than-32-characters";
    let jwt_secret = dir.write("jwt", &format!("{secret}\n"));
    let password = dir.write("password", "db-password\n");
    let key = dir.0.join("core.key").display().to_string();
    let of_2_4 = [
      ("KOMODO_TITLE", "My servers"),
      ("KOMODO_HOST", "https://komodo.example.org"),
      ("KOMODO_JWT_SECRET_FILE", jwt_secret.as_str()),
      ("KOMODO_PRIVATE_KEY_FILE", key.as_str()),
      ("KOMODO_ENCRYPTION_KEY_FILE", "/run/secrets/encryption.key"),
      ("KOMODO_DATABASE_ADDRESS", "mongo:27017"),
      ("KOMODO_MONGO_USERNAME", "admin"),
      ("KOMODO_MONGO_PASSWORD_FILE", password.as_str()),
      ("komodo_port", "9121"),
      ("KOMODO_CORS_ALLOWED_ORIGINS", ""),
    ];
    let config = load(&of_2_4).unwrap();
    assert_eq!(config.title, "My servers");
    assert_eq!(config.host, "https://komodo.example.org");
    assert_eq!(config.jwt_secret, secret);
    assert_eq!(config.private_key, format!("file:{key}"));
    assert_eq!(
      config.encryption_key,
      "file:/run/secrets/encryption.key"
    );
    assert_eq!(config.database.address, "mongo:27017");
    assert_eq!(config.database.username, "admin");
    assert_eq!(config.database.password, "db-password");
    assert_eq!(config.port, 9121);
    // And the database it opens is still 2.4's.
    assert_eq!(config.database.db_name, "komodo");

    let new_names = of_2_4
      .map(|(name, value)| (name.replace(OLD_PREFIX, PREFIX), value));
    let new_names = new_names
      .iter()
      .map(|(name, value)| (name.as_str(), *value))
      .collect::<Vec<_>>();
    assert_eq!(
      format!("{:?}", load(&new_names).unwrap()),
      format!("{config:?}")
    );
  }

  /// A setting under both names has the value of the new one, in
  /// whichever form each is given. The old one is named, never its
  /// value, and there is no "set twice" error.
  #[test]
  fn the_new_name_counts_when_both_are_set() {
    let dir = TestDir::new("both_names");
    let new_file = dir.write("new", "new\n");
    let old_file = dir.write("old", "old\n");
    let unreadable = dir.0.join("missing").display().to_string();
    let ignored = |vars: &[(&str, &str)]| {
      let (vars, ignored) = rename_old_variables(os_vars(vars));
      assert!(!format!("{ignored:?}").contains("hunter2"));
      assert!(vars.iter().all(|(name, _)| {
        !name.to_string_lossy().contains("KOMODO")
      }));
      ignored
    };
    for (vars, names) in [
      (
        [("TEGU_JWT_SECRET", "new"), ("KOMODO_JWT_SECRET", "old")],
        "KOMODO_JWT_SECRET",
      ),
      (
        [
          ("TEGU_JWT_SECRET", "new"),
          ("KOMODO_JWT_SECRET_FILE", old_file.as_str()),
        ],
        "KOMODO_JWT_SECRET_FILE",
      ),
      // It isn't even read.
      (
        [
          ("TEGU_JWT_SECRET", "new"),
          ("KOMODO_JWT_SECRET_FILE", unreadable.as_str()),
        ],
        "KOMODO_JWT_SECRET_FILE",
      ),
      (
        [
          ("TEGU_JWT_SECRET_FILE", new_file.as_str()),
          ("KOMODO_JWT_SECRET", "old"),
        ],
        "KOMODO_JWT_SECRET",
      ),
      (
        [
          ("TEGU_JWT_SECRET_FILE", new_file.as_str()),
          ("KOMODO_JWT_SECRET_FILE", old_file.as_str()),
        ],
        "KOMODO_JWT_SECRET_FILE",
      ),
      (
        [("tegu_jwt_secret", "new"), ("Komodo_Jwt_Secret", "old")],
        "Komodo_Jwt_Secret",
      ),
    ] {
      for vars in [vars, [vars[1], vars[0]]] {
        assert_eq!(ignored(&vars), [names], "{vars:?}");
        assert_eq!(
          load(&vars).unwrap().jwt_secret,
          "new",
          "{vars:?}"
        );
      }
    }
    // Also where one of the two has an even older name.
    for vars in [
      [
        ("TEGU_MONGO_USERNAME", "new"),
        ("KOMODO_DATABASE_USERNAME", "old"),
      ],
      [
        ("TEGU_DATABASE_USERNAME", "new"),
        ("KOMODO_MONGO_USERNAME", "old"),
      ],
    ] {
      assert_eq!(ignored(&vars), [vars[1].0]);
      assert_eq!(load(&vars).unwrap().database.username, "new");
    }
    // A name which ends in `_FILE` itself is no file of another one.
    let vars =
      [("TEGU_SSL_KEY", "x"), ("KOMODO_SSL_KEY_FILE", "/old.pem")];
    assert_eq!(ignored(&vars), [""; 0]);
    assert_eq!(load(&vars).unwrap().ssl_key_file, "/old.pem");
    // The key file of 2.4 isn't checked when it doesn't count.
    let short = dir.write("short.key", "hunter2");
    let vars = [
      ("TEGU_PRIVATE_KEY", "file:/new/core.key"),
      ("KOMODO_PRIVATE_KEY_FILE", short.as_str()),
    ];
    assert_eq!(ignored(&vars), ["KOMODO_PRIVATE_KEY_FILE"]);
    assert_eq!(
      load(&vars).unwrap().private_key,
      "file:/new/core.key"
    );
    // Within one of the names, the rules are those of [EnvSource].
    let config = load(&[
      ("KOMODO_JWT_SECRET", "value"),
      ("KOMODO_JWT_SECRET_FILE", &old_file),
    ])
    .unwrap();
    assert_eq!(config.jwt_secret, "old");
  }

  /// Which database Core opens isn't guessed: a line left over from an
  /// earlier upgrade or restore would open another one, and look like
  /// lost data. Every other setting has one warning, as above.
  #[test]
  fn two_names_with_two_databases_are_refused() {
    let dir = TestDir::new("two_databases");
    let same = dir.write("same", "mongodb://a:hunter2@same\n");
    let other = dir.write("other", "mongodb://a:hunter2@other\n");
    let blank = dir.write("blank", "\n");
    let missing = dir.0.join("missing").display().to_string();
    let uri = "mongodb://a:hunter2@same";
    for (old, new) in [
      (
        ("KOMODO_DATABASE_URI", "hunter2"),
        ("TEGU_DATABASE_URI", uri),
      ),
      (("KOMODO_MONGO_URI", "hunter2"), ("TEGU_DATABASE_URI", uri)),
      (("KOMODO_DATABASE_URI", "hunter2"), ("TEGU_MONGO_URI", uri)),
      (
        ("Komodo_Database_Uri", "hunter2"),
        ("tegu_database_uri", uri),
      ),
      (
        ("KOMODO_DATABASE_ADDRESS", "hunter2:1"),
        ("TEGU_DATABASE_ADDRESS", "hunter2:2"),
      ),
      (
        ("KOMODO_DATABASE_DB_NAME", "hunter2"),
        ("TEGU_DATABASE_DB_NAME", "hunter2_restored"),
      ),
      // By what the files hold.
      (
        ("KOMODO_DATABASE_URI_FILE", other.as_str()),
        ("TEGU_DATABASE_URI", uri),
      ),
      (
        ("KOMODO_DATABASE_URI_FILE", other.as_str()),
        ("TEGU_DATABASE_URI_FILE", same.as_str()),
      ),
      // Nobody knows what it holds.
      (
        ("KOMODO_DATABASE_URI_FILE", missing.as_str()),
        ("TEGU_DATABASE_URI", uri),
      ),
    ] {
      for vars in [[old, new], [new, old]] {
        let e = format!("{:#}", load(&vars).unwrap_err());
        assert!(
          e.contains(&format!("{} and {}", old.0, new.0)),
          "{e}"
        );
        assert!(!e.contains("hunter2"), "{e}");
      }
    }
    // The same value twice, or no value under one of them.
    for vars in [
      [("KOMODO_DATABASE_URI", uri), ("TEGU_DATABASE_URI", uri)],
      [("KOMODO_MONGO_URI", uri), ("TEGU_DATABASE_URI_FILE", &same)],
      [("KOMODO_DATABASE_URI_FILE", &same), ("TEGU_MONGO_URI", uri)],
      [("KOMODO_DATABASE_URI", uri), ("TEGU_DATABASE_URI", " ")],
      [
        ("KOMODO_DATABASE_URI_FILE", &blank),
        ("TEGU_MONGO_URI", uri),
      ],
    ] {
      assert_eq!(load(&vars).unwrap().database.uri, uri, "{vars:?}");
    }
  }

  /// Files which both hold nothing set nothing, rather than stop Core
  /// with one name set twice.
  #[test]
  fn two_files_which_hold_nothing_set_nothing() {
    let dir = TestDir::new("both_blank");
    let new = dir.write("new", "");
    let old = dir.write("old", "\n");
    let title = CoreConfig::default().title;
    for vars in [
      [
        ("TEGU_TITLE_FILE", new.as_str()),
        ("KOMODO_TITLE_FILE", &old),
      ],
      [
        ("KOMODO_TITLE_FILE", old.as_str()),
        ("TEGU_TITLE_FILE", &new),
      ],
      [("TEGU_TITLE_FILE", new.as_str()), ("KOMODO_TITLE", " ")],
    ] {
      let config =
        load(&vars).unwrap_or_else(|e| panic!("{vars:?} | {e:#}"));
      assert_eq!(config.title, title, "{vars:?}");
      let (_, ignored) = rename_old_variables(os_vars(&vars));
      assert_eq!(ignored, [""; 0], "{vars:?}");
    }
  }

  /// One old name in two spellings stops Core as it did in 2.4, by the
  /// names which are in the admin's file. Not when they don't count.
  #[test]
  fn an_old_name_set_twice_is_told_as_written() {
    let twice = [("KOMODO_TITLE", "hunter2"), ("komodo_title", "b")];
    let e = format!("{:#}", load(&twice).unwrap_err());
    assert!(e.contains("KOMODO_TITLE"), "{e}");
    assert!(e.contains("komodo_title"), "{e}");
    assert!(!e.contains("hunter2"), "{e}");
    let [a, b] = twice;
    let config = load(&[a, b, ("TEGU_TITLE", "new")]).unwrap();
    assert_eq!(config.title, "new");
    let config = load(&[a, ("komodo_title", "")]).unwrap();
    assert_eq!(config.title, "hunter2");
    // Read by the first spelling, as before: no setting of Core.
    load(&[
      ("KOMODO_CLI_CONFIG_PATHS", "/a"),
      ("komodo_cli_config_paths", "/b"),
    ])
    .unwrap();
  }

  /// A blank variable counts as not set, as everywhere: a compose file
  /// which passes `TEGU_X: ${TEGU_X:-}` must not hide the value set
  /// under the old name. But a variable which can be empty is set.
  #[test]
  fn a_blank_new_name_does_not_hide_the_old_one() {
    let dir = TestDir::new("blank_new_name");
    let blank_file = dir.write("blank", " \n");
    let old_file = dir.write("old", "old\n");
    for new in [
      ("TEGU_JWT_SECRET", ""),
      ("TEGU_JWT_SECRET", " , "),
      ("TEGU_JWT_SECRET_FILE", ""),
      ("TEGU_JWT_SECRET_FILE", &blank_file),
    ] {
      for old in [
        ("KOMODO_JWT_SECRET", "old"),
        ("KOMODO_JWT_SECRET_FILE", old_file.as_str()),
      ] {
        let vars = [new, old];
        let (_, ignored) = rename_old_variables(os_vars(&vars));
        assert_eq!(ignored, [""; 0], "{vars:?}");
        assert_eq!(
          load(&vars).unwrap().jwt_secret,
          "old",
          "{vars:?}"
        );
      }
    }
    // A blank old name sets nothing, so nothing is ignored.
    let vars = [("TEGU_TITLE", "new"), ("KOMODO_TITLE", "")];
    assert_eq!(rename_old_variables(os_vars(&vars)).1, [""; 0]);
    assert_eq!(load(&vars).unwrap().title, "new");

    let vars = [
      ("TEGU_X_FRAME_OPTIONS", ""),
      ("KOMODO_X_FRAME_OPTIONS", "DENY"),
    ];
    assert_eq!(
      rename_old_variables(os_vars(&vars)).1,
      ["KOMODO_X_FRAME_OPTIONS"]
    );
    assert_eq!(load(&vars).unwrap().x_frame_options, "");
    let vars = [("KOMODO_X_FRAME_OPTIONS", "")];
    assert_eq!(load(&vars).unwrap().x_frame_options, "");
  }

  /// Only names which start with the old prefix are turned, and Core
  /// only speaks of old names when it reads one.
  #[test]
  fn variables_of_others_are_left_alone() {
    let others = os_vars(&[
      ("COMPOSE_KOMODO_BACKUPS_PATH", "/etc/komodo/backups"),
      ("MY_KOMODO_TITLE", "x"),
      ("KOMODO", "x"),
      ("KOMODOTITLE", "x"),
      ("TZ", "Etc/UTC"),
      ("PATH", "/bin"),
    ]);
    let (vars, ignored) = rename_old_variables(others.clone());
    assert_eq!(vars, others);
    assert_eq!(ignored, [""; 0]);
    assert!(!old_names_in_use(&others));
    // Nothing Core reads, so nothing of Core's is ignored.
    let (_, ignored) = rename_old_variables(os_vars(&[
      ("TEGU_TEST_MONGO_URI", "x"),
      ("KOMODO_TEST_MONGO_URI", "x"),
    ]));
    assert_eq!(ignored, [""; 0]);
    for (name, value, in_use) in [
      ("KOMODO_TITLE", "x", true),
      ("komodo_jwt_secret_file", "/x", true),
      ("KOMODO_MONGO_URI", "x", true),
      ("KOMODO_CONFIG_PATH", "/x", true),
      ("KOMODO_CLI_MAX_BACKUPS", "3", true),
      ("KOMODO_TITLE", " ", false),
      ("KOMODO_HSOT", "x", false),
      ("KOMODO_OIDC_ENABLED", "true", false),
      ("TEGU_TITLE", "x", false),
    ] {
      let vars = os_vars(&[(name, value)]);
      assert_eq!(old_names_in_use(&vars), in_use, "{name}={value}");
    }
  }

  /// The settings of 2.4 which are gone are named under either name,
  /// as they were set.
  #[test]
  fn removed_settings_are_named_under_both_names() {
    for name in ["KOMODO_OIDC_ENABLED", "TEGU_OIDC_ENABLED"] {
      let warning =
        removed::warning(removed::CORE, os_vars(&[(name, "true")]))
          .unwrap();
      assert!(warning.ends_with(&format!(": {name}")), "{warning}");
      load(&[(name, "true")]).unwrap();
    }
  }

  /// The database is chosen by its name: with another default, Core
  /// would open an empty one after an upgrade, and let the first
  /// visitor become the admin.
  #[test]
  fn the_default_database_stays_komodo() {
    assert_eq!(load(&[]).unwrap().database.db_name, "komodo");
    let dir = TestDir::new("default_database");
    dir.write(
      ".default.config.toml",
      include_str!("../../../../config/core.config.toml"),
    );
    let path = dir.0.display().to_string();
    let config = load(&[("KOMODO_CONFIG_PATHS", &path)]).unwrap();
    assert_eq!(config.database.db_name, "komodo");
  }

  /// The image's healthcheck asks the port Core listens on, whichever
  /// name set it.
  #[test]
  fn the_healthcheck_reads_both_names() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = TestDir::new("healthcheck");
    // Prints what it was asked, and fails, so both tries show.
    let curl = dir.write("curl", "#!/bin/sh\necho \"$*\"\nexit 1\n");
    std::fs::set_permissions(
      &curl,
      std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let asked = |vars: &[(&str, &str)]| {
      let output = std::process::Command::new("/bin/sh")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/healthcheck.sh"))
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", dir.0.display()))
        .envs(vars.iter().copied())
        .output()
        .unwrap();
      String::from_utf8(output.stdout).unwrap()
    };
    let http = |port: u16| {
      format!(
        "-fs http://localhost:{port}/version\n\
        -fsSk https://localhost:{port}/version\n"
      )
    };
    let https =
      |port: u16| format!("-fsSk https://localhost:{port}/version\n");
    for (vars, expected) in [
      (&[][..], http(9120)),
      (&[("TEGU_PORT", "1")], http(1)),
      (&[("KOMODO_PORT", "2")], http(2)),
      (&[("TEGU_PORT", "1"), ("KOMODO_PORT", "2")], http(1)),
      (&[("TEGU_PORT", ""), ("KOMODO_PORT", "2")], http(2)),
      (&[("TEGU_SSL_ENABLED", "true")], https(9120)),
      (&[("KOMODO_SSL_ENABLED", "true")], https(9120)),
      (
        &[
          ("TEGU_SSL_ENABLED", "false"),
          ("KOMODO_SSL_ENABLED", "true"),
        ],
        http(9120),
      ),
    ] {
      assert_eq!(asked(vars), expected, "{vars:?}");
    }
  }

  /// A key file variable gives the field `file:<path>`, which Core
  /// reads itself: the key file is created when it doesn't exist.
  #[test]
  fn encryption_key_files_are_passed_as_key_file_specs() {
    let config = load(&[
      ("TEGU_ENCRYPTION_KEY_FILE", "/secrets/encryption.key"),
      (
        "TEGU_LAST_ENCRYPTION_KEY_FILE",
        "/secrets/encryption.old.key",
      ),
    ])
    .unwrap();
    assert_eq!(config.encryption_key, "file:/secrets/encryption.key");
    assert_eq!(
      config.last_encryption_key.as_deref(),
      Some("file:/secrets/encryption.old.key")
    );
  }

  /// D-X2: TEGU_PRIVATE_KEY_FILE names Core's key file (a
  /// `file:` spec Core creates when missing and rotates), as
  /// TEGU_ENCRYPTION_KEY_FILE does, rather than holding the key.
  /// A file holding what the inline key accepts still loads, as the
  /// same key (32 raw bytes and the line break `echo` writes too,
  /// mogh_pki 4.1); a raw value shorter than 32 bytes, which the old
  /// variable trimmed and zero padded into a key, stops Core naming
  /// the variable and the file, never the value (it would load as
  /// another, or a guessable, key). A read-only key file loads, and
  /// its rotation fails before anything changes.
  #[test]
  fn the_private_key_file_is_the_key_file() {
    use mogh_pki::{EncodedKeyPair, PkiKind, RotatableKeyPair};
    let config =
      load(&[("TEGU_PRIVATE_KEY_FILE", "/secrets/core.key")])
        .unwrap();
    assert_eq!(config.private_key, "file:/secrets/core.key");
    // The file wins over the plain variable, as for every `_FILE`.
    let config = load(&[
      ("TEGU_PRIVATE_KEY", "file:/config/keys/core.key"),
      ("TEGU_PRIVATE_KEY_FILE", "/secrets/core.key"),
    ])
    .unwrap();
    assert_eq!(config.private_key, "file:/secrets/core.key");

    let dir = TestDir::new("private_key_file");
    let pair = EncodedKeyPair::generate(PkiKind::Mutual).unwrap();
    let raw = "0123456789abcdefghijklmnopqrstuv";
    let raw_public =
      RotatableKeyPair::from_private_key_spec(PkiKind::Mutual, raw)
        .unwrap()
        .load()
        .public
        .clone();
    let loaded = |contents: &str, name: &str| {
      let path = dir.write(name, contents);
      let config = load(&[("TEGU_PRIVATE_KEY_FILE", &path)]).unwrap();
      RotatableKeyPair::from_private_key_spec(
        PkiKind::Mutual,
        &config.private_key,
      )
      .map(|keys| keys.load().public.clone())
    };
    // PKCS#8: pem (with its trailing newline) and base64 der.
    let pem = format!("{}\n", pair.private.as_pem());
    assert_eq!(loaded(&pem, "pem.key").unwrap(), pair.public);
    assert_eq!(
      loaded(&format!("{}\n", pair.private()), "der.key").unwrap(),
      pair.public
    );
    // Exactly 32 raw bytes, as written with `printf %s`, and with
    // the one line break `echo` (or an editor) writes: the same key.
    assert_eq!(loaded(raw, "raw.key").unwrap(), raw_public);
    assert_eq!(
      loaded(&format!("{raw}\n"), "raw-newline.key").unwrap(),
      raw_public
    );
    assert_eq!(
      loaded(&format!("{raw}\r\n"), "raw-crlf.key").unwrap(),
      raw_public
    );
    // A raw value shorter than 32 bytes stops Core, whatever the case
    // of the variable's name. A file holding nothing is the key
    // loading's error, a missing file is created (as before).
    for (contents, name) in [
      ("hunter2", "short.key"),
      ("hunter2\n", "short-newline.key"),
      ("  hunter2  \n", "short-spaces.key"),
      (&raw[..31], "31.key"),
    ] {
      let path = dir.write(name, contents);
      for variable in
        ["TEGU_PRIVATE_KEY_FILE", "komodo_private_key_file"]
      {
        let e = load(&[(variable, &path)]).unwrap_err();
        let e = format!("{e:#}");
        assert!(e.contains("TEGU_PRIVATE_KEY_FILE"), "{e}");
        assert!(e.contains(&path), "{e}");
        assert!(e.contains("shorter than 32 bytes"), "{e}");
        assert!(e.contains("periphery key gen"), "{e}");
        assert!(!e.contains("hunter2"), "{e}");
        assert!(!e.contains(&raw[..31]), "{e}");
      }
    }
    let blank = dir.write("blank.key", " \n");
    let config = load(&[("TEGU_PRIVATE_KEY_FILE", &blank)]).unwrap();
    assert!(
      RotatableKeyPair::from_private_key_spec(
        PkiKind::Mutual,
        &config.private_key
      )
      .is_err()
    );
    let missing = dir.0.join("missing.key").display().to_string();
    let config =
      load(&[("TEGU_PRIVATE_KEY_FILE", &missing)]).unwrap();
    assert_eq!(config.private_key, format!("file:{missing}"));

    // A read-only key file in a read-only directory (a mounted
    // secret) loads; its rotation fails, changing nothing.
    let secrets = dir.0.join("secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    let path = secrets.join("core.key");
    std::fs::write(&path, &pem).unwrap();
    let read_only = |path: &std::path::Path, mode| {
      use std::os::unix::fs::PermissionsExt as _;
      std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(mode),
      )
      .unwrap();
    };
    read_only(&path, 0o400);
    read_only(&secrets, 0o500);
    let keys = RotatableKeyPair::from_private_key_spec(
      PkiKind::Mutual,
      &format!("file:{}", path.display()),
    )
    .unwrap();
    assert_eq!(keys.load().public, pair.public);
    // Root writes a read-only directory anyway: nothing to check.
    let writable = std::fs::write(secrets.join("probe"), "").is_ok();
    if !writable {
      let e = keys.begin_rotation().err().unwrap();
      let e = format!("{e:#}");
      assert!(e.contains("core.key.next"), "{e}");
      assert!(e.contains("Permission denied"), "{e}");
      assert_eq!(keys.load().public, pair.public);
    }
    read_only(&secrets, 0o700);
  }

  /// Compose files template optional variables as `${X:-}`, which
  /// sets them blank: a blank variable leaves the config file's value,
  /// and so does a list of nothing but commas. It used to set "" and
  /// clear the list, and stop Core for a number or boolean.
  #[test]
  fn blank_variables_leave_the_config_file_value() {
    let dir = TestDir::new("blank");
    dir.write(
      "config.toml",
      "title = \"File Title\"\njwt_ttl = \"2-day\"\ntrusted_proxies = [\"10.0.0.1\"]\n",
    );
    let paths = dir.0.display().to_string();
    let config = load(&[
      ("TEGU_CONFIG_PATHS", &paths),
      ("TEGU_TITLE", ""),
      ("TEGU_JWT_TTL", "  "),
      ("TEGU_TRUSTED_PROXIES", " , "),
      ("TEGU_PORT", ""),
      ("TEGU_UI_WRITE_DISABLED", " "),
      ("TEGU_JWT_SECRET_FILE", ""),
    ])
    .unwrap();
    assert_eq!(config.title, "File Title");
    assert_eq!(config.jwt_ttl, Timelength::TwoDays);
    assert_eq!(config.trusted_proxies, ["10.0.0.1"]);
    assert_eq!(config.port, 9120);
    assert!(!config.ui_write_disabled);
  }

  /// The security headers are left out when empty, so their
  /// variables can empty them.
  #[test]
  fn security_header_variables_can_empty_the_header() {
    let config = load(&[
      ("TEGU_X_CONTENT_TYPE_OPTIONS", ""),
      ("TEGU_X_FRAME_OPTIONS", ""),
      ("TEGU_X_XSS_PROTECTION", " "),
      ("TEGU_REFERRER_POLICY", ""),
      ("TEGU_CONTENT_SECURITY_POLICY", ""),
    ])
    .unwrap();
    assert_eq!(config.x_content_type_options, "");
    assert_eq!(config.x_frame_options, "");
    assert_eq!(config.x_xss_protection, "");
    assert_eq!(config.referrer_policy, "");
    assert_eq!(config.content_security_policy, "");
  }

  /// A value the field can't take stops Core with an error naming the
  /// variable, never the value (which may be a secret). Booleans and
  /// numbers are read trimmed, booleans in any case.
  #[test]
  fn errors_name_the_variable_never_the_value() {
    for (var, value) in [
      // A name of 2.4 is told by its new name.
      ("KOMODO_PORT", "hunter2"),
      ("TEGU_PORT", "hunter2"),
      ("TEGU_JWT_TTL", "hunter2"),
      ("TEGU_UI_WRITE_DISABLED", "hunter2"),
      ("TEGU_LOGGING_LEVEL", "hunter2"),
    ] {
      let e = format!("{:#}", load(&[(var, value)]).unwrap_err());
      let var = var.replace(OLD_PREFIX, PREFIX);
      assert!(e.contains(&var), "{var} | {e}");
      assert!(!e.contains("hunter2"), "{var} | {e}");
    }
    let dir = TestDir::new("errors");
    let missing = dir.0.join("missing").display().to_string();
    let e = format!(
      "{:#}",
      load(&[("TEGU_JWT_SECRET_FILE", &missing)]).unwrap_err()
    );
    assert!(e.contains("TEGU_JWT_SECRET_FILE"), "{e}");
    assert!(e.contains(&missing), "{e}");
    let config = load(&[
      ("TEGU_PORT", " 9121 "),
      ("TEGU_UI_WRITE_DISABLED", "TRUE"),
    ])
    .unwrap();
    assert_eq!(config.port, 9121);
    assert!(config.ui_write_disabled);
  }

  /// A variable of a section sets that field only: the file's other
  /// fields of the section stay, also under the section's older name
  /// (`[mongo]`).
  #[test]
  fn variables_set_one_field_of_a_config_file_section() {
    let dir = TestDir::new("sections");
    dir.write(
      "config.toml",
      "[mongo]\naddress = \"file:27017\"\nusername = \"file-user\"\n",
    );
    let paths = dir.0.display().to_string();
    let config = load(&[
      ("TEGU_CONFIG_PATHS", &paths),
      ("TEGU_DATABASE_PASSWORD", "env-password"),
    ])
    .unwrap();
    assert_eq!(config.database.address, "file:27017");
    assert_eq!(config.database.username, "file-user");
    assert_eq!(config.database.password, "env-password");
    // The environment's value of a field the file has too wins.
    let config = load(&[
      ("TEGU_CONFIG_PATHS", &paths),
      ("TEGU_DATABASE_ADDRESS", "env:27017"),
    ])
    .unwrap();
    assert_eq!(config.database.address, "env:27017");
    assert_eq!(config.database.username, "file-user");
  }

  /// `TZ` sets the timezone when TEGU_TIMEZONE doesn't, also when
  /// TEGU_TIMEZONE is blank.
  #[test]
  fn tz_is_the_timezone_unless_the_setting_is_set() {
    let config =
      load(&[("TZ", "Etc/UTC"), ("TEGU_TIMEZONE", "")]).unwrap();
    assert_eq!(config.timezone, "Etc/UTC");
    let config = load(&[("TZ", "")]).unwrap();
    assert_eq!(config.timezone, "");
  }

  /// Without config files, the config is the defaults.
  #[test]
  fn without_config_files_the_config_is_the_default() {
    assert_eq!(
      format!("{:?}", load(&[]).unwrap()),
      format!("{:?}", CoreConfig::default())
    );
  }

  /// TEGU_CONFIG_PATH(S) and TEGU_CONFIG_KEYWORD(S) choose the
  /// files.
  #[test]
  fn the_loader_variables_choose_the_config_files() {
    let dir = TestDir::new("loader");
    dir.write("core.config.toml", "title = \"Core\"\n");
    dir.write("other.toml", "title = \"Other\"\n");
    let path = dir.0.display().to_string();
    for (paths, keywords, title) in [
      ("TEGU_CONFIG_PATHS", "TEGU_CONFIG_KEYWORDS", "Core"),
      ("TEGU_CONFIG_PATH", "TEGU_CONFIG_KEYWORD", "Core"),
      ("KOMODO_CONFIG_PATHS", "KOMODO_CONFIG_KEYWORDS", "Core"),
      ("KOMODO_CONFIG_PATH", "KOMODO_CONFIG_KEYWORD", "Core"),
    ] {
      let config =
        load(&[(paths, &path), (keywords, "core.*")]).unwrap();
      assert_eq!(config.title, title);
      let config =
        load(&[(paths, &path), (keywords, "other.*")]).unwrap();
      assert_eq!(config.title, "Other");
    }
    // The default keywords.
    let config = load(&[("TEGU_CONFIG_PATHS", &path)]).unwrap();
    assert_eq!(config.title, "Core");
    // No files, though the old name gives some.
    let config = load(&[
      ("TEGU_CONFIG_PATHS", ""),
      ("KOMODO_CONFIG_PATHS", &path),
    ])
    .unwrap();
    assert_eq!(config.title, CoreConfig::default().title);
    // The upgrade reads the secrets of 2.4 out of the same files.
    dir.write("core.config.toml", "[secrets]\nTOKEN = \"hunter2\"\n");
    for name in ["TEGU_CONFIG_PATHS", "KOMODO_CONFIG_PATHS"] {
      let secrets =
        read_old_secrets(os_vars(&[(name, &path)])).unwrap();
      assert_eq!(secrets["TOKEN"], "hunter2", "{name}");
    }
  }

  /// The table is the variables of [ROWS]: each old name kept, and
  /// each variable tested.
  #[test]
  fn the_environment_keeps_its_variable_names() {
    let mut names = core_env_source().names().unwrap();
    names.sort();
    let mut rows = ROWS.iter().map(|row| row.var).collect::<Vec<_>>();
    rows.sort();
    assert_eq!(names, rows);
  }

  /// The words of `text` which are variable names: uppercase letters,
  /// digits and `_`, starting with `prefix` (or `TZ`).
  fn variables_in<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
    text
      .split(|c: char| {
        !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
      })
      .filter(|word| word.starts_with(prefix) || *word == "TZ")
      .collect()
  }

  /// Every variable the config template (its `Env:` lines) and the
  /// compose env file name is one Core reads: a variable of the
  /// table or the loader, an older name, or a `_FILE` of either.
  #[test]
  fn the_documented_variables_are_read() {
    let template =
      include_str!("../../../../config/core.config.toml");
    let compose = include_str!("../../../../compose/core.env");
    let mut names = core_env_source().names().unwrap();
    names.extend(loader_env().names().unwrap());
    names.extend(ALIASES.iter().map(|(older, _)| older.to_string()));
    names.extend(loader_env().alias_names());
    let is_read = |var: &str| {
      var == "TZ"
        || names.iter().any(|name| {
          name == var
            || var.strip_suffix("_FILE") == Some(name.as_str())
        })
    };
    let env_lines =
      template.lines().filter(|line| line.contains("Env:"));
    // Under either name: both are read.
    let documented = [PREFIX, OLD_PREFIX]
      .into_iter()
      .flat_map(|prefix| {
        env_lines
          .clone()
          .flat_map(move |line| variables_in(line, prefix))
          .chain(variables_in(compose, prefix))
      })
      .map(|name| name.replacen(OLD_PREFIX, PREFIX, 1))
      .collect::<Vec<_>>();
    assert!(documented.len() > 60, "{documented:?}");
    for var in &documented {
      assert!(is_read(var), "{var} is documented, but not read");
    }
    // And the other way round: the table is derived from the config
    // type, so a field added to it gets a variable, which has to be
    // documented (an `Env:` line in the config template), under its
    // own name or an older one.
    let undocumented = core_env_source()
      .names()
      .unwrap()
      .into_iter()
      .filter(|name| {
        !documented.contains(name)
          && !ALIASES.iter().any(|(older, current)| {
            current == name
              && documented.iter().any(|name| name == older)
          })
      })
      .collect::<Vec<_>>();
    assert!(
      undocumented.is_empty(),
      "read, but not documented in config/core.config.toml: {undocumented:?}"
    );
  }

  /// A variable [removed] tells about does nothing, and one which did
  /// something in 2.4 (the `Env:` lines of its config template) is
  /// still read under its new name or told about.
  #[test]
  fn a_variable_of_2_4_is_read_or_warned_about() {
    let mut names = core_env_source().names().unwrap();
    names.extend(loader_env().names().unwrap());
    names.extend(ALIASES.iter().map(|(older, _)| older.to_string()));
    names.extend(loader_env().alias_names());
    names.push(String::from("TZ"));
    for name in removed::CORE {
      let new_name = name.replacen(OLD_PREFIX, PREFIX, 1);
      assert!(!names.contains(&new_name), "{name} is read");
    }
    let of_2_4 =
      include_str!("../../tests/fixtures/core.config-2.4.toml")
        .lines()
        .filter(|line| line.contains("Env:"))
        .flat_map(|line| variables_in(line, OLD_PREFIX))
        .collect::<Vec<_>>();
    assert!(of_2_4.len() > 100, "{of_2_4:?}");
    for var in of_2_4 {
      let without_file = var.strip_suffix("_FILE").unwrap_or(var);
      assert!(
        [var, without_file].iter().any(|var| {
          names.contains(&var.replacen(OLD_PREFIX, PREFIX, 1))
            || removed::CORE.contains(var)
        }),
        "{var} of 2.4 is neither read nor warned about"
      );
    }
  }
}
