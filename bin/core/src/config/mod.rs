use std::{
  collections::HashMap,
  ffi::OsString,
  path::{Path, PathBuf},
  sync::{Mutex, OnceLock},
};

use anyhow::Context;
use colored::Colorize;
use mogh_config::{
  ConfigLoader, EnvSource, Loaded, LoaderEnv, LoaderSettings,
  UnknownKey,
};
use mogh_pki::{
  EncodedKeyPair, PkiKind, RotatableKeyPair, SpkiPublicKey,
  pq::HybridPublicKey,
};
use serde_json::{Map, Value};
use tegu_client::entities::config::{core::CoreConfig, removed};

mod env;
mod km_file;

/// Should call in startup to ensure Core errors without valid private key.
pub fn core_keys() -> &'static RotatableKeyPair {
  static CORE_KEYS: OnceLock<RotatableKeyPair> = OnceLock::new();
  CORE_KEYS.get_or_init(|| {
    RotatableKeyPair::from_private_key_spec(
      PkiKind::Mutual,
      &core_config().private_key,
    )
    .unwrap()
  })
}

/// The public key of a Core key pair as an agent pins it: the
/// X25519 key, with the fingerprint of the ML-DSA-65 key behind it
/// when the private key carries one (`<public key>.<fingerprint>`).
/// An agent before v2.4 takes the part before the `.`.
///
/// To show the key. A post-quantum key which doesn't load is logged,
/// and the public key told alone: what tells a key for an agent
/// to pin takes [pinned_public_key].
pub fn hybrid_public_key(keys: &EncodedKeyPair) -> String {
  pinned_public_key(keys).unwrap_or_else(|e| {
    warn!("{e:#} | Telling its public key alone");
    keys.public.to_string()
  })
}

/// [hybrid_public_key] for a key which an agent is told to pin
/// (the next key of a Core key rotation): an error when its
/// post-quantum key doesn't load. Told alone, the agent would
/// pin the key without it, and accept Core's logins with less than
/// they prove now.
pub fn pinned_public_key(
  keys: &EncodedKeyPair,
) -> anyhow::Result<String> {
  keys
    .hybrid_public_key(PkiKind::Mutual)
    .map(|public_key| public_key.to_string())
    .context(
      "Failed to load the post-quantum key of Core's private key",
    )
}

/// [hybrid_public_key] of the key Core logs in with ([core_keys]):
/// what `GetCoreInfo` and the startup log tell, to copy into an
/// agent's `core_public_keys`. The post-quantum key is made from
/// its seed to tell its fingerprint, so the result is kept until the
/// key changes (a rotation, [add_core_post_quantum_key]).
pub fn core_public_key() -> String {
  let keys = core_keys().load();
  let mut told = TOLD_CORE_PUBLIC_KEY
    .lock()
    .unwrap_or_else(|e| e.into_inner());
  if let Some((public_key, hybrid)) = told.as_ref()
    && *public_key == keys.public
  {
    return hybrid.clone();
  }
  let hybrid = hybrid_public_key(&keys);
  *told = Some((keys.public.clone(), hybrid.clone()));
  hybrid
}

/// [core_public_key] as last told, by the X25519 key it is of.
static TOLD_CORE_PUBLIC_KEY: Mutex<Option<(SpkiPublicKey, String)>> =
  Mutex::new(None);

/// Gives Core's private key file a post-quantum (ML-DSA-65) key when
/// it has none: a key file from before v2.4. The public key stays
/// the same, so every agent still accepts Core, and pins the
/// post-quantum key at the next login. Call at startup, before any
/// connection.
///
/// A failure is logged: Core keeps its key, and its logins prove the
/// X25519 key alone (eg. a read-only key file, like the mount of a
/// secret). So is a key given inline, which is left as it is. Both
/// logs say how the key gets one ([ADD_TO_THE_SAME_KEY]). From
/// mogh_pki 4.2.1, a key file under `/run/secrets/` fails too, also
/// one Core can write: it may be a copy of a secret, which the next
/// start of the container writes again, without the post-quantum
/// key.
pub fn add_core_post_quantum_key() {
  let keys = core_keys();
  match keys.add_post_quantum_key() {
    Ok(true) => info!(
      "Added a post-quantum (ML-DSA-65) key to the private key file{}: logins prove it too from now on, and each agent pins it at the next one. A Core before v2.4 can't read the file anymore (see the v2.4 release notes on downgrading)",
      keys
        .path()
        .map(|path| format!(" {path:?}"))
        .unwrap_or_default()
    ),
    Ok(false) => {}
    Err(e) => warn!(
      "No post-quantum key was added to the private key: logins prove the X25519 key alone until it has one. If its file is read-only or a secret: {ADD_TO_THE_SAME_KEY} | {e:#}"
    ),
  }
  // The same X25519 key, told with another fingerprint now.
  *TOLD_CORE_PUBLIC_KEY
    .lock()
    .unwrap_or_else(|e| e.into_inner()) = None;
  let post_quantum = keys
    .load()
    .hybrid_public_key(PkiKind::Mutual)
    .is_ok_and(|public_key| public_key.is_post_quantum());
  if !post_quantum && keys.path().is_none() {
    info!(
      "The private key given inline has no post-quantum key, so logins prove the X25519 key alone. To prove both: {ADD_TO_THE_SAME_KEY}"
    );
  }
}

/// How a Core key which Core can't add a post-quantum key to (one
/// given inline, a read-only key file, or a secret) gets one. It has
/// to stay the same key: every agent pins its public key, and
/// Tegu reaches none of them anymore to tell them a new one.
const ADD_TO_THE_SAME_KEY: &str = "put the same key in a file which persists and Core can write (private_key = \"file:<path>\"). Core adds the post-quantum key there and keeps its public key, and the file then holds the key to use from now on. Don't use a new key instead: every agent refuses Core with it";

/// The query Core connects to the agent with, naming the host of
/// the config field 'host'. An error when that is no url with a host:
/// only Core -> agent connections need it, so they fail with it
/// rather than Core as a whole.
pub fn core_connection_query() -> anyhow::Result<&'static str> {
  static CORE_HOSTNAME: OnceLock<Option<String>> = OnceLock::new();
  CORE_HOSTNAME
    .get_or_init(|| {
      let host = url::Url::parse(&core_config().host)
        .ok()?
        .host()?
        .to_string();
      Some(format!("core={}", urlencoding::encode(&host)))
    })
    .as_deref()
    .context(
      "Failed to parse config field 'host' as URL with a host, eg. 'https://tegu.example.com'",
    )
}

/// The `periphery_public_keys` of the config: each a key (pem or base64
/// der) or `file:/path` (pki's own spec rule, `HybridPublicKey::from_spec`:
/// the path trimmed, read and parse errors name the file). One which
/// can't be read is left out with a warning: no agent logs in
/// with it.
///
/// A key may come with the fingerprint of its post-quantum key
/// behind it (`<public key>.<fingerprint>`, as the agent logs its
/// key at startup): an agent let in by it has to prove both.
/// Where the key reads and what stands behind it doesn't (a
/// mistyped fingerprint), the key stays listed with a fingerprint no
/// key has: its agent is refused until the entry is corrected,
/// rather than let in by another entry of the key, or held to
/// whichever post-quantum key it proves first.
pub fn periphery_public_keys() -> Option<&'static [HybridPublicKey]> {
  static PERIPHERY_PUBLIC_KEYS: OnceLock<
    Option<Vec<HybridPublicKey>>,
  > = OnceLock::new();
  PERIPHERY_PUBLIC_KEYS
    .get_or_init(|| {
      core_config()
        .periphery_public_keys
        .as_ref()
        .map(|public_keys| read_public_keys(public_keys))
    })
    .as_deref()
}

fn read_public_keys(specs: &[String]) -> Vec<HybridPublicKey> {
  specs
    .iter()
    .filter_map(|spec| {
      let e = match HybridPublicKey::from_spec(PkiKind::Mutual, spec)
      {
        Ok(key) => return Some(key),
        Err(e) => e,
      };
      let Some(public_key) = key_before_unread_fingerprint(spec)
      else {
        warn!("Failed to read an agent public key of 'periphery_public_keys' | {e:#}");
        return None;
      };
      warn!(
        "Failed to read the post-quantum key fingerprint given with the agent public key {public_key} in 'periphery_public_keys' | {e:#} | An agent with this key is refused until the entry is corrected"
      );
      Some(HybridPublicKey {
        public_key,
        post_quantum: Some(
          crate::connection::unprovable_fingerprint(),
        ),
      })
    })
    .collect()
}

/// The public key of an entry of `periphery_public_keys` which
/// reads as `<public key>.<fingerprint>` up to the fingerprint:
/// split as `HybridPublicKey::parse` splits it.
fn key_before_unread_fingerprint(
  spec: &str,
) -> Option<SpkiPublicKey> {
  let contents = match mogh_pki::key_spec_path(spec).ok()? {
    Some(path) => std::fs::read_to_string(path).ok()?,
    None => spec.to_string(),
  };
  let (public_key, _) = contents
    .trim()
    .rsplit_once(mogh_pki::pq::HYBRID_SEPARATOR)?;
  SpkiPublicKey::from_maybe_pem(PkiKind::Mutual, public_key).ok()
}

pub fn monitoring_interval() -> async_timing_util::Timelength {
  static MONITORING_INTERVAL: OnceLock<
    async_timing_util::Timelength,
  > = OnceLock::new();
  *MONITORING_INTERVAL.get_or_init(|| {
    core_config().monitoring_interval.try_into().unwrap_or_else(
      |_| {
        error!("Invalid 'monitoring_interval', using default 15-sec");
        async_timing_util::Timelength::FifteenSeconds
      },
    )
  })
}

const INCLUDE_FILE_NAME: &str = ".kcoreinclude";

/// Loads the config files (the files listed, and in the directories
/// listed the files the keywords match), with the environment's
/// variables over them. A file which exists but doesn't load
/// (doesn't parse, can't be read) is an error naming it, and a
/// variable which doesn't is an error naming it, never a value in
/// them (mogh_config): Core doesn't start without the settings they
/// hold, eg. a 'jwt_secret' or 'trusted_proxies'.
///
/// A key of a config file no config field takes (a typo, a renamed
/// or removed field) is returned beside the config, for Core to log
/// once its logger is up ([log_unknown_config_keys]).
fn load_config_files(
  paths: &[&Path],
  keywords: &[&str],
  loader: &LoaderSettings,
  env: &EnvSource,
) -> mogh_config::Result<Loaded<CoreConfig>> {
  ConfigLoader {
    paths,
    match_wildcards: keywords,
    include_file_name: INCLUDE_FILE_NAME,
    merge_nested: loader.merge_nested_config,
    extend_array: loader.extend_config_arrays,
    debug_print: loader.config_debug,
  }
  .load_with_env_reporting(env)
}

/// The variables of the config loading itself, read from the
/// environment before the config files (they say which files), the
/// table every app of mogh_config reads ([LoaderEnv]):
///
/// - `TEGU_CONFIG_PATHS` (or `TEGU_CONFIG_PATH`): the config
///   files or directories, merged in order (later ones override
///   earlier ones). Default: `/config`, which in the image holds the
///   bundled default config (`/config/.default.config.toml`). Blank
///   loads no file: the defaults, with the environment.
/// - `TEGU_CONFIG_KEYWORDS` (or `TEGU_CONFIG_KEYWORD`): the files
///   of the config directories which are loaded, those whose whole
///   name matches one of these wildcard patterns. Default:
///   `*config.*`.
/// - `TEGU_MERGE_NESTED_CONFIG`, `TEGU_EXTEND_CONFIG_ARRAYS`:
///   merge nested config objects / extend arrays across the config
///   files. Default: `true`.
/// - `TEGU_CONFIG_DEBUG`: print which files and variables the config
///   is loaded from.
fn loader_env() -> LoaderEnv {
  LoaderEnv::new(env::PREFIX)
    .default_paths(["/config"])
    .allow_empty_paths()
}

pub fn core_config() -> &'static CoreConfig {
  static CORE_CONFIG: OnceLock<CoreConfig> = OnceLock::new();
  CORE_CONFIG.get_or_init(|| {
    let (config, unknown_keys, backup_note) =
      load_core_config(std::env::vars_os().collect()).unwrap_or_else(
        |e| panic!("Failed to load the Core config | {e:#}"),
      );
    let _ = UNKNOWN_CONFIG_KEYS.set(unknown_keys);
    let _ = BACKUP_SETTINGS_NOTE.set(backup_note);
    config
  })
}

/// The keys of the config files no config field takes, found when
/// [core_config] loaded. The config sets up the logger, so they are
/// logged after it ([log_unknown_config_keys]).
static UNKNOWN_CONFIG_KEYS: OnceLock<Vec<UnknownKey>> =
  OnceLock::new();

/// Warns about each key of the config files no config field takes
/// (a typo such as `disable_user_registraton`, a field renamed or
/// removed), naming the file and the key, never the value: the
/// setting it was meant for has its default. Called once logging is
/// set up.
pub fn log_unknown_config_keys() {
  for key in UNKNOWN_CONFIG_KEYS.get().into_iter().flatten() {
    warn!("{key}");
  }
}

/// Warns about the variables of the environment which did something up
/// to 2.4, by the name they are set under ([removed]). Called once
/// logging is set up.
pub fn log_removed_variables() {
  if let Some(warning) =
    removed::warning(removed::CORE, std::env::vars_os())
  {
    warn!("{warning}");
  }
}

/// What [km_file] has to say about the backup settings, found when
/// [core_config] loaded.
static BACKUP_SETTINGS_NOTE: OnceLock<Option<String>> =
  OnceLock::new();

/// Where the backup settings came from when a `komodo.cli.*` file
/// gave them, or why old backups aren't pruned.
pub fn backup_settings_note() -> Option<&'static str> {
  BACKUP_SETTINGS_NOTE.get()?.as_deref()
}

/// The `secrets` of the config files, which 2.4 filled in where an
/// address of an alert destination referred to them. Only for the
/// upgrade: no config field takes them, so Core warns about the
/// setting without its values like about every other it doesn't know
/// ([log_unknown_config_keys]).
///
/// Blocks, and reads the files again.
pub fn old_secrets() -> anyhow::Result<HashMap<String, String>> {
  read_old_secrets(std::env::vars_os().collect())
}

fn read_old_secrets(
  vars: Vec<(OsString, OsString)>,
) -> anyhow::Result<HashMap<String, String>> {
  let (vars, _) = env::rename_old_variables(vars);
  let loader = loader_env().read_vars(vars)?;
  let paths = loader
    .config_paths
    .iter()
    .map(PathBuf::as_path)
    .collect::<Vec<_>>();
  let keywords = loader
    .config_keywords
    .iter()
    .map(String::as_str)
    .collect::<Vec<_>>();
  let config = ConfigLoader {
    paths: &paths,
    match_wildcards: &keywords,
    include_file_name: INCLUDE_FILE_NAME,
    merge_nested: loader.merge_nested_config,
    extend_array: loader.extend_config_arrays,
    debug_print: false,
  }
  .load::<Map<String, Value>>()?;
  let secrets = config.get("secrets").and_then(Value::as_object);
  Ok(
    secrets
      .into_iter()
      .flatten()
      .filter_map(|(name, value)| {
        Some((name.clone(), value.as_str()?.to_string()))
      })
      .collect(),
  )
}

/// Core's config: the config files at TEGU_CONFIG_PATHS, with the
/// variables of `vars` (the process environment) over them, see
/// [env::core_env_source], and the keys of the config files no
/// config field takes ([UnknownKey]).
///
/// The variables of an install which came from Komodo 2.4 get their
/// new names first ([env::rename_old_variables]): everything after
/// that only knows those. Said on stdout, as the logger isn't up yet
/// and an error below names a variable by its new name.
fn load_core_config(
  vars: Vec<(OsString, OsString)>,
) -> anyhow::Result<(CoreConfig, Vec<UnknownKey>, Option<String>)> {
  if env::old_names_in_use(&vars) {
    println!(
      "{}: Settings named KOMODO_... are read as TEGU_..., the new name, which messages use too. The old names keep working",
      "INFO".green(),
    );
  }
  env::refuse_old_name_set_twice(&vars)?;
  env::refuse_two_databases(&vars)?;
  let (vars, ignored) = env::rename_old_variables(vars);
  if !ignored.is_empty() {
    println!(
      "{}: Ignored, as the same setting is set under its new name TEGU_... too: {}",
      "WARN".yellow(),
      ignored.join(", "),
    );
  }
  env::refuse_short_raw_key_file(&vars)?;
  let loader = loader_env().read_vars(vars.clone())?;
  if loader.config_paths.is_empty() {
    println!(
      "{}: No config paths found, using the default config with the environment",
      "INFO".green(),
    );
  } else {
    println!(
      "{}: {}: {:?}",
      "INFO".green(),
      "Config File Keywords".dimmed(),
      loader.config_keywords,
    );
  }
  let paths = loader
    .config_paths
    .iter()
    .map(PathBuf::as_path)
    .collect::<Vec<_>>();
  let keywords = loader
    .config_keywords
    .iter()
    .map(String::as_str)
    .collect::<Vec<_>>();
  let env = env::core_env_source().with_vars(vars.clone());
  let Loaded {
    mut config,
    unknown_keys,
    ..
  } = load_config_files(&paths, &keywords, &loader, &env)?;
  let backup_note = km_file::apply(
    &mut config,
    &paths,
    &keywords,
    &loader,
    &env,
    &vars,
  );
  Ok((config, unknown_keys, backup_note))
}

#[cfg(test)]
mod tests {
  use super::*;

  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "tegu_core_config_test_{}_{name}",
        std::process::id()
      ));
      let _ = std::fs::remove_dir_all(&path);
      std::fs::create_dir_all(&path).unwrap();
      TestDir(path)
    }

    fn write(&self, file: &str, contents: &str) -> PathBuf {
      let path = self.0.join(file);
      std::fs::write(&path, contents).unwrap();
      path
    }
  }

  impl Drop for TestDir {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.0);
    }
  }

  /// K-B-3: what Core's log says to do about a key it can't add a
  /// post-quantum key to works, for every form a key can be given
  /// inline in: the same key in a file Core can write gets one, with
  /// the public key every agent pins, and what the file then
  /// holds proves both when it is given inline again.
  #[test]
  fn an_inline_core_key_gets_a_post_quantum_key_in_a_key_file() {
    let dir = TestDir::new("add_to_the_same_key");
    // As a version before v2.4 generated it: the X25519 key alone.
    let private = mogh_pki::Pkcs8PrivateKey::from_raw_bytes(
      PkiKind::Mutual,
      &[7; 32],
    )
    .unwrap();
    for (form, inline) in [
      ("base64", private.as_str().to_string()),
      ("pem", private.as_pem()),
      ("raw", "a".repeat(32)),
    ] {
      let load = |spec: &str| {
        RotatableKeyPair::from_private_key_spec(PkiKind::Mutual, spec)
          .unwrap()
      };
      let hybrid = |keys: &RotatableKeyPair| {
        keys.load().hybrid_public_key(PkiKind::Mutual).unwrap()
      };
      let given_inline = load(&inline);
      assert!(
        !given_inline.add_post_quantum_key().unwrap(),
        "{form}"
      );
      assert!(!hybrid(&given_inline).is_post_quantum(), "{form}");

      // As an editor, or `echo`, writes it.
      let file = dir.write(form, &format!("{inline}\n"));
      let in_file = load(&format!("file:{}", file.display()));
      assert!(in_file.add_post_quantum_key().unwrap(), "{form}");
      assert!(hybrid(&in_file).is_post_quantum(), "{form}");
      assert_eq!(
        in_file.load().public,
        given_inline.load().public,
        "{form}"
      );

      let inline_again =
        load(&std::fs::read_to_string(&file).unwrap());
      assert_eq!(hybrid(&inline_again), hybrid(&in_file), "{form}");
    }
  }

  /// A config file which doesn't load keeps Core from starting,
  /// rather than Core starting without its settings. The error names
  /// the file, never a value in it.
  #[test]
  fn config_files_which_do_not_parse_fail_the_load() {
    let dir = TestDir::new("unloadable");
    let loader = loader_env()
      .read_vars(Vec::<(OsString, OsString)>::new())
      .unwrap();
    let env =
      env::core_env_source().with_vars(Vec::<(&str, &str)>::new());
    dir.write(".default.config.toml", "title = \"Tegu\"");
    dir.write("config.toml", "# nothing set yet\n");
    let paths = [dir.0.as_path()];
    load_config_files(&paths, &["*config.*"], &loader, &env).unwrap();
    for (file, contents) in [
      (
        "config.toml",
        "ui_write_disabled = true\ntrusted_proxies = [\"hunter2\"",
      ),
      (
        "config.toml",
        "jwt_secret = \"hunter2\"\njwt_secret = \"x\"",
      ),
      ("config.yaml", "jwt_secret: [hunter2"),
      ("config.json", r#"{ "jwt_secret": "hunter2" "#),
    ] {
      let _ = std::fs::remove_file(dir.0.join("config.toml"));
      let path = dir.write(file, contents);
      let e =
        load_config_files(&paths, &["*config.*"], &loader, &env)
          .unwrap_err()
          .to_string();
      assert!(e.contains(&path.display().to_string()), "{e}");
      assert!(!e.contains("hunter2"), "{e}");
      std::fs::remove_file(path).unwrap();
    }
  }

  /// Agent public keys are read with pki's spec rule: a file
  /// spec with whitespace around its path is the file (it was taken
  /// as a path with the spaces), inline keys as they are, and a key
  /// which can't be read is left out. A key which reads, followed by
  /// what is no fingerprint, stays listed with a fingerprint nothing
  /// proves.
  #[test]
  fn periphery_public_keys_are_read_like_pki_specs() {
    let dir = TestDir::new("periphery_keys");
    let file_key =
      mogh_pki::EncodedKeyPair::generate(PkiKind::Mutual).unwrap();
    let path = dir.0.join("periphery.pub");
    file_key.public.write_pem_sync(&path).unwrap();
    let inline_key =
      mogh_pki::EncodedKeyPair::generate(PkiKind::Mutual).unwrap();
    // As the agent logs its key: with the fingerprint of its
    // post-quantum key.
    let pinned = mogh_pki::EncodedKeyPair::generate(PkiKind::Mutual)
      .unwrap()
      .hybrid_public_key(PkiKind::Mutual)
      .unwrap();
    assert!(pinned.is_post_quantum());
    let pinned_path = dir.0.join("pinned.pub");
    std::fs::write(&pinned_path, format!("{pinned}\n")).unwrap();
    // A file with a fingerprint cut short.
    let mistyped_path = dir.0.join("mistyped.pub");
    let mistyped = pinned.to_string();
    std::fs::write(
      &mistyped_path,
      format!("{}\n", &mistyped[..mistyped.len() - 2]),
    )
    .unwrap();
    let keys = read_public_keys(&[
      format!(" file: {} ", path.display()),
      inline_key.public.to_string(),
      pinned.to_string(),
      format!("file:{}", pinned_path.display()),
      format!("file:{}", dir.0.join("missing.pub").display()),
      String::from("file:"),
      // What follows the key is no fingerprint: inline, with
      // nothing behind the separator, and in a file.
      format!("{}.not-a-fingerprint", inline_key.public),
      format!("{}.", file_key.public),
      format!(" file:{} ", mistyped_path.display()),
      // No key in front of it.
      String::from("not-a-key.not-a-fingerprint"),
      format!("not-a-key.{}", pinned.post_quantum.as_ref().unwrap()),
      format!("file:{}", dir.0.join("missing.pub.x").display()),
    ]);
    let unprovable = |public_key: &SpkiPublicKey| HybridPublicKey {
      public_key: public_key.clone(),
      post_quantum: Some(crate::connection::unprovable_fingerprint()),
    };
    assert_eq!(
      keys,
      [
        HybridPublicKey::classical(file_key.public.clone()),
        HybridPublicKey::classical(inline_key.public.clone()),
        pinned.clone(),
        pinned.clone(),
        unprovable(&inline_key.public),
        unprovable(&file_key.public),
        unprovable(&pinned.public_key),
      ]
    );
    // No post-quantum key has that fingerprint, and it is none of a
    // key which reads.
    assert_ne!(
      Some(crate::connection::unprovable_fingerprint()),
      pinned.post_quantum
    );
  }

  /// A Core key whose post-quantum key doesn't load is shown alone,
  /// and is an error where an agent would pin it like that (the
  /// next key of a Core key rotation).
  #[test]
  fn a_key_is_not_told_for_pinning_without_its_post_quantum_key() {
    let keys =
      mogh_pki::EncodedKeyPair::generate(PkiKind::Mutual).unwrap();
    let hybrid =
      keys.hybrid_public_key(PkiKind::Mutual).unwrap().to_string();
    assert_ne!(hybrid, keys.public.to_string());
    assert_eq!(hybrid_public_key(&keys), hybrid);
    assert_eq!(pinned_public_key(&keys).unwrap(), hybrid);

    // A private key which doesn't read.
    let broken = mogh_pki::EncodedKeyPair {
      private: String::from("no private key").into(),
      public: keys.public.clone(),
    };
    assert_eq!(hybrid_public_key(&broken), keys.public.to_string());
    let e = pinned_public_key(&broken).unwrap_err();
    assert_eq!(
      e.to_string(),
      "Failed to load the post-quantum key of Core's private key"
    );
  }

  /// The config template the image ships (config/core.config.toml,
  /// `/config/.default.config.toml` in the image) holds no key Core
  /// doesn't take, loaded as Core loads it (D-L9); a typo in a config
  /// file is reported, naming the file and the key, never the value
  /// (it was dropped silently, then printed by mogh_config before
  /// the logger ran).
  #[test]
  fn config_file_keys_core_does_not_take_are_reported() {
    let dir = TestDir::new("unknown_keys");
    let template =
      include_str!("../../../../config/core.config.toml");
    dir.write(".default.config.toml", template);
    let load = || {
      load_core_config(vec![(
        OsString::from("TEGU_CONFIG_PATHS"),
        OsString::from(dir.0.as_os_str()),
      )])
      .unwrap_or_else(|e| panic!("{e:#}"))
    };
    let (_, unknown_keys, _) = load();
    assert!(unknown_keys.is_empty(), "{unknown_keys:#?}");

    let file = dir.write(
      "config.toml",
      "ui_write_disabeld = true
       [database]
       pasword = \"hunter2\"
",
    );
    let (config, unknown_keys, _) = load();
    assert!(!config.ui_write_disabled);
    let mut unknown = unknown_keys
      .iter()
      .map(|key| (key.file.as_path(), key.path.as_str()))
      .collect::<Vec<_>>();
    unknown.sort();
    assert_eq!(
      unknown,
      [
        (file.as_path(), "database.pasword"),
        (file.as_path(), "ui_write_disabeld"),
      ]
    );
    for key in &unknown_keys {
      let line = key.to_string();
      assert!(line.contains("is no config field"), "{line}");
      assert!(!line.contains("hunter2"), "{line}");
    }
  }

  /// The settings of the features which v3 removed: a config file
  /// which still has them is reported as above, their variables are
  /// ignored, and Core starts with both.
  #[test]
  fn the_settings_of_removed_features_do_not_stop_core() {
    const REMOVED: [(&str, &str); 28] = [
      ("disable_confirm_dialog", "true"),
      ("disable_init_resources", "true"),
      ("enable_fancy_toml", "true"),
      ("sync_directory", "\"/syncs\""),
      ("action_directory", "\"/action-cache\""),
      ("action_listen_address", "\"127.0.0.1:0\""),
      ("unhealthy_alert_dwell", "\"1-min\""),
      ("resource_poll_interval", "\"1-hr\""),
      ("repo_directory", "\"/repo-cache\""),
      ("webhook_secret", "\"a_random_secret\""),
      ("webhook_base_url", "\"https://hooks.example.com\""),
      ("extra_hosts", "[\"https://10.0.0.5:9120\"]"),
      ("init_admin_signing_key", "\"hunter2\""),
      ("transparent_mode", "true"),
      ("local_auth", "false"),
      ("enable_new_users", "true"),
      ("disable_user_registration", "true"),
      ("disable_local_user_registration", "true"),
      ("disable_oidc_user_registration", "true"),
      ("disable_non_admin_create", "true"),
      ("signed_request_timestamp_tolerance_ms", "5000"),
      ("signed_request_post_quantum_signatures", "\"required\""),
      ("auth_login_start_limit", "10"),
      ("auth_login_start_window_seconds", "30"),
      ("oidc_enabled", "true"),
      ("oidc_client_secret", "\"hunter2\""),
      ("google_oauth_client_secret", "\"hunter2\""),
      ("oidc_token_exchange_enabled", "true"),
    ];
    let dir = TestDir::new("removed_settings");
    let mut contents = String::from("title = \"Old install\"\n");
    let mut vars = vec![(
      OsString::from("KOMODO_CONFIG_PATHS"),
      OsString::from(dir.0.as_os_str()),
    )];
    for (key, value) in REMOVED {
      contents.push_str(&format!("{key} = {value}\n"));
      vars.push((
        format!("KOMODO_{}", key.to_uppercase()).into(),
        value.trim_matches('"').into(),
      ));
    }
    // The credentials were tables, the first two with variables of its own.
    contents.push_str(
      "[aws]\naccess_key_id = \"hunter2\"\n\
      [github_oauth]\nid = \"app\"\nsecret = \"hunter2\"\n\
      [[git_provider]]\ndomain = \"github.com\"\n\
      [[image_registry]]\ndomain = \"docker.io\"\n\
      [secrets]\nTOKEN = \"hunter2\"\n",
    );
    vars.push(("KOMODO_AWS_ACCESS_KEY_ID".into(), "hunter2".into()));
    dir.write("config.toml", &contents);
    let (config, unknown_keys, _) = load_core_config(vars.clone())
      .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(config.title, "Old install");
    for key in &unknown_keys {
      let line = key.to_string();
      assert!(!line.contains("hunter2"), "{line}");
    }
    // The upgrade still finds the secrets.
    assert_eq!(
      read_old_secrets(vars).unwrap(),
      HashMap::from([("TOKEN".into(), "hunter2".into())])
    );
    let mut unknown = unknown_keys
      .iter()
      .map(|key| key.path.as_str())
      .collect::<Vec<_>>();
    unknown.sort();
    let mut removed = REMOVED
      .iter()
      .map(|(key, _)| *key)
      .chain([
        "aws",
        "github_oauth",
        "git_provider",
        "image_registry",
        "secrets",
      ])
      .collect::<Vec<_>>();
    removed.sort();
    assert_eq!(unknown, removed);
  }

  /// The config file of 2.4.0 as it came, for who mounted a copy of
  /// it: Core starts with it, and reports what it no longer has.
  #[test]
  fn a_2_4_config_file_still_loads() {
    let dir = TestDir::new("config_2_4");
    let file = dir.write(
      "core.config.toml",
      include_str!("../../tests/fixtures/core.config-2.4.toml"),
    );
    let (config, unknown_keys, _) = load_core_config(vec![(
      "KOMODO_CONFIG_PATHS".into(),
      file.into(),
    )])
    .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(config.host, "https://komodo.example.com");
    assert_eq!(config.port, 9120);
    assert_eq!(unknown_keys.len(), 44, "{unknown_keys:?}");
    for key in &unknown_keys {
      // The credentials for AWS were a table.
      let variable = format!("KOMODO_{}", key.path.to_uppercase());
      assert!(
        key.path == "aws"
          || removed::CORE.contains(&variable.as_str()),
        "{key}"
      );
    }
  }

  /// Core's security headers default to mogh_server's (D-L11):
  /// `X-XSS-Protection: 0` (it was `1; mode=block`, which Core
  /// set itself over the lib's default), and the config template
  /// states that default.
  #[test]
  fn security_header_defaults_are_mogh_servers() {
    use mogh_server::ServerConfig;
    struct LibDefaults;
    impl ServerConfig for LibDefaults {
      fn port(&self) -> u16 {
        0
      }
    }
    let config = CoreConfig::default();
    let core = &config;
    assert_eq!(core.x_xss_protection(), "0");
    for (core, lib) in [
      (core.x_xss_protection(), LibDefaults.x_xss_protection()),
      (
        core.x_content_type_options(),
        LibDefaults.x_content_type_options(),
      ),
      (core.x_frame_options(), LibDefaults.x_frame_options()),
      (core.referrer_policy(), LibDefaults.referrer_policy()),
      (
        core.content_security_policy(),
        LibDefaults.content_security_policy(),
      ),
    ] {
      assert_eq!(core, lib);
    }
    let dir = TestDir::new("security_headers");
    dir.write(
      ".default.config.toml",
      include_str!("../../../../config/core.config.toml"),
    );
    let (template, ..) = load_core_config(vec![(
      OsString::from("TEGU_CONFIG_PATHS"),
      OsString::from(dir.0.as_os_str()),
    )])
    .unwrap();
    assert_eq!(template.x_xss_protection, "0");
  }
}
