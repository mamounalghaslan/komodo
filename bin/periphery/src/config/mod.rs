use std::{
  ffi::OsString,
  path::{Path, PathBuf},
  sync::OnceLock,
};

use clap::Parser;
use colored::Colorize;
use mogh_config::{
  ConfigLoader, EnvSource, Loaded, LoaderDebug, LoaderEnv,
  LoaderSettings, UnknownKey,
};
use tegu_client::entities::{
  config::{
    periphery::{
      CliArgs, OLD_ROOT_DIRECTORY, PeripheryConfig, ROOT_DIRECTORY,
      cannot_look_at,
    },
    removed,
  },
  logger::LogLevel,
};
use tracing::Level;

mod env;

pub fn periphery_args() -> &'static CliArgs {
  static PERIPHERY_ARGS: OnceLock<CliArgs> = OnceLock::new();
  PERIPHERY_ARGS.get_or_init(|| {
    // The test binary's own arguments (test filters) aren't
    // the agent's: tests run with the default config.
    if cfg!(test) {
      CliArgs::parse_from(["periphery"])
    } else {
      CliArgs::parse()
    }
  })
}

pub fn periphery_config() -> &'static PeripheryConfig {
  static PERIPHERY_CONFIG: OnceLock<PeripheryConfig> =
    OnceLock::new();
  PERIPHERY_CONFIG.get_or_init(|| {
    let (config, unknown_keys) = load_periphery_config(
      periphery_args(),
      std::env::vars_os().collect(),
    )
    .unwrap_or_else(|e| {
      panic!("Failed to load the agent's config | {e:#}")
    });
    let _ = UNKNOWN_CONFIG_KEYS.set(unknown_keys);
    config
  })
}

/// The keys of the config files no config field takes, found when
/// [periphery_config] loaded. The config sets up the logger, so they
/// are logged after it ([log_unknown_config_keys]).
static UNKNOWN_CONFIG_KEYS: OnceLock<Vec<UnknownKey>> =
  OnceLock::new();

/// Warns about each key of the config files no config field takes
/// (a typo such as `allowed_ip`, a field renamed or removed), naming
/// the file and the key, never the value: the setting it was meant
/// for has its default. Called once logging is set up.
pub fn log_unknown_config_keys() {
  for key in UNKNOWN_CONFIG_KEYS.get().into_iter().flatten() {
    warn!("{key}");
  }
}

/// Warns about the variables of the environment which did something up
/// to 2.4, by name ([removed]). Called once logging is set up.
pub fn log_removed_variables() {
  if let Some(warning) =
    removed::warning(removed::PERIPHERY, std::env::vars_os())
  {
    warn!("{warning}");
  }
}

/// Logs the folder the agent keeps its keys in, which depends on what
/// exists when nothing sets it. Says so when the other one of the two
/// defaults is there as well: with keys in it, they may be the ones
/// Core knows.
pub fn log_root_directory() {
  let root = &periphery_config().root_directory;
  info!("Folder of the agent: {root:?}");
  match other_root_note(
    root,
    [Path::new(ROOT_DIRECTORY), Path::new(OLD_ROOT_DIRECTORY)],
  ) {
    Some((Level::WARN, note)) => warn!("{note}"),
    Some((_, note)) => info!("{note}"),
    None => {}
  }
}

/// What to say about the one of the two `defaults` which `root` isn't.
/// A warning when it holds the private key of an agent, or may hold one
/// as it can't be looked at: it may be the one Core knows.
fn other_root_note(
  root: &Path,
  defaults: [&Path; 2],
) -> Option<(Level, String)> {
  let other = match defaults {
    [new, old] if root == new => old,
    [new, old] if root == old => new,
    _ => return None,
  };
  if let Some(e) = cannot_look_at(other)
    .or_else(|| cannot_look_at(&other.join("keys")))
  {
    Some((
      Level::WARN,
      format!(
        "There may be keys in {other:?} too, which are not used. The agent can't look at them | {e}"
      ),
    ))
  } else if other.join("keys").is_dir() {
    let key = other.join("keys/periphery.key");
    let level = if key.exists() || cannot_look_at(&key).is_some() {
      Level::WARN
    } else {
      Level::INFO
    };
    Some((
      level,
      format!(
        "There are keys in {other:?} too, which are not used. To use them, set 'root_directory' (PERIPHERY_ROOT_DIRECTORY) to {other:?}"
      ),
    ))
  } else if other.is_dir() {
    Some((
      Level::INFO,
      format!(
        "{other:?} exists too. It holds no keys and is not used"
      ),
    ))
  } else {
    None
  }
}

/// An error, which stops the agent, when its folder is a link which
/// leads nowhere. Only its own key would stop it otherwise, which can be
/// in another place: it would then trust the first Core which connects.
pub fn check_root_directory(root: &Path) -> anyhow::Result<()> {
  if root.is_symlink() && matches!(root.try_exists(), Ok(false)) {
    return Err(anyhow::anyhow!(
      "The folder of the agent, {root:?}, is a link which leads nowhere. Is its disk mounted? The agent doesn't start without the keys in it. If they are in another folder, set 'root_directory' (PERIPHERY_ROOT_DIRECTORY) to that one"
    ));
  }
  Ok(())
}

/// The agent's config: the config files of `--config-path` (else
/// PERIPHERY_CONFIG_PATHS), with the variables of `vars` (the process
/// environment) over them, see [env::periphery_env_source], and
/// `--log-level` over both; and the keys of the config files no
/// config field takes ([UnknownKey]).
fn load_periphery_config(
  args: &CliArgs,
  vars: Vec<(OsString, OsString)>,
) -> anyhow::Result<(PeripheryConfig, Vec<UnknownKey>)> {
  env::refuse_blank_core_public_keys(&vars)?;
  env::refuse_short_raw_key_file(&vars)?;
  let loader = loader_env().read_vars(vars.clone())?;

  let config_paths =
    args.config_path.as_ref().unwrap_or(&loader.config_paths);
  if config_paths.is_empty() {
    println!(
      "{}: No config paths found, using the default config with the environment",
      "INFO".green(),
    );
  }
  let paths = config_paths
    .iter()
    .map(PathBuf::as_path)
    .collect::<Vec<_>>();
  let keywords = args
    .config_keyword
    .as_ref()
    .unwrap_or(&loader.config_keywords)
    .iter()
    .map(String::as_str)
    .collect::<Vec<_>>();
  let Loaded {
    mut config,
    unknown_keys,
    ..
  } = load_config_files(
    &paths,
    &keywords,
    args,
    &loader,
    &env::periphery_env_source().with_vars(vars),
  )?;

  // The environment's blank PERIPHERY_CORE_PUBLIC_KEYS is refused
  // above: one set here without a key is the config file's.
  if config
    .core_public_keys
    .as_deref()
    .is_some_and(|keys| keys.iter().all(|key| key.trim().is_empty()))
  {
    return Err(anyhow::anyhow!(
      "'core_public_keys' is set in the config file, but holds no key. {}",
      env::NO_CORE_KEY_FIX
    ));
  }
  // `--log-level` wins over PERIPHERY_LOGGING_LEVEL, which wins over
  // the config file's `logging.level`.
  if let Some(level) = args.log_level {
    config.logging.level = LogLevel::from(level);
  }
  // An empty path (eg. `PERIPHERY_HEALTH_FILE=`) disables the file.
  config.health_file = config
    .health_file
    .filter(|path| !path.as_os_str().is_empty());
  // Without a service name of its own, the agent's traces would export
  // under the app's name, "Tegu", like Core's: eg. the agent of
  // the bundled compose files, which has no config file.
  if config.logging.opentelemetry_service_name.trim().is_empty() {
    config.logging.opentelemetry_service_name =
      DEFAULT_OPENTELEMETRY_SERVICE_NAME.to_string();
  }
  Ok((config, unknown_keys))
}

/// The OpenTelemetry service name the agent's traces export under
/// when the config sets none.
const DEFAULT_OPENTELEMETRY_SERVICE_NAME: &str = "Periphery";

/// The variables of the config loading itself, read from the
/// environment before the config files (they say which files), the
/// table every app of mogh_config reads ([LoaderEnv]). The command
/// line arguments of the same name win over them.
///
/// - `PERIPHERY_CONFIG_PATHS` (or `PERIPHERY_CONFIG_PATH`): the
///   config files or directories, merged in order (later ones
///   override earlier ones). Default: none, the defaults with the
///   environment.
/// - `PERIPHERY_CONFIG_KEYWORDS` (or `PERIPHERY_CONFIG_KEYWORD`): the
///   files of the config directories which are loaded, those whose
///   whole name matches one of these wildcard patterns. Default:
///   `*config.*`.
/// - `PERIPHERY_MERGE_NESTED_CONFIG`, `PERIPHERY_EXTEND_CONFIG_ARRAYS`:
///   merge nested config objects / extend arrays (eg. `allowed_ips`,
///   `core_public_keys`) across the config files. Default: `true`.
///
/// No variable prints what the loading reads: `--log-level debug` (or
/// `trace`) does ([load_config_files]).
fn loader_env() -> LoaderEnv {
  LoaderEnv::new("PERIPHERY_").debug(LoaderDebug::NoVariable)
}

const INCLUDE_FILE_NAME: &str = ".peripheryinclude";

/// Loads the config files (the files listed, and in the directories
/// listed the files the keywords match), with the environment's
/// variables over them. A file which exists but doesn't load
/// (doesn't parse, can't be read) is an error naming it, and a
/// variable which doesn't is an error naming it, never a value in
/// them (mogh_config): without its settings this would be an
/// agent with an inbound server for any client.
///
/// A key of a config file no config field takes (a typo, a renamed
/// or removed field) is returned beside the config, for the agent to
/// log once its logger is up ([log_unknown_config_keys]).
fn load_config_files(
  paths: &[&Path],
  keywords: &[&str],
  args: &CliArgs,
  loader: &LoaderSettings,
  env: &EnvSource,
) -> mogh_config::Result<Loaded<PeripheryConfig>> {
  ConfigLoader {
    paths,
    match_wildcards: keywords,
    include_file_name: INCLUDE_FILE_NAME,
    merge_nested: args
      .merge_nested_config
      .unwrap_or(loader.merge_nested_config),
    extend_array: args
      .extend_config_arrays
      .unwrap_or(loader.extend_config_arrays),
    debug_print: args
      .log_level
      .map(|level| {
        level == tracing::Level::DEBUG
          || level == tracing::Level::TRACE
      })
      .unwrap_or_default(),
  }
  .load_with_env_reporting(env)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test_dir::test_dir;

  /// The config template (config/periphery.config.toml, copied to
  /// eg. /config/periphery.config.toml) holds no key the agent
  /// doesn't take, loaded as the agent loads it (D-L9); a typo in a
  /// config file is reported, naming the file and the key, never the
  /// value.
  #[test]
  fn config_file_keys_periphery_does_not_take_are_reported() {
    let dir = test_dir("config_unknown_keys");
    let file = dir.join("periphery.config.toml");
    let args = CliArgs::parse_from(["periphery"]);
    let load = || {
      load_periphery_config(
        &args,
        vec![(
          OsString::from("PERIPHERY_CONFIG_PATHS"),
          OsString::from(dir.as_os_str()),
        )],
      )
      .unwrap_or_else(|e| panic!("{e:#}"))
    };
    std::fs::write(
      &file,
      include_str!("../../../../config/periphery.config.toml"),
    )
    .unwrap();
    let (_, unknown_keys) = load();
    assert!(unknown_keys.is_empty(), "{unknown_keys:#?}");

    std::fs::write(
      &file,
      "allowed_ip = [\"10.0.0.1\"]\n[logging]\nlevell = \"hunter2\"\n",
    )
    .unwrap();
    let (config, unknown_keys) = load();
    assert!(config.allowed_ips.networks().is_empty());
    let mut unknown = unknown_keys
      .iter()
      .map(|key| (key.file.as_path(), key.path.as_str()))
      .collect::<Vec<_>>();
    unknown.sort();
    assert_eq!(
      unknown,
      [
        (file.as_path(), "allowed_ip"),
        (file.as_path(), "logging.levell")
      ]
    );
    assert!(
      unknown_keys
        .iter()
        .all(|key| !key.to_string().contains("hunter2"))
    );
  }

  /// The agent tells about the other default folder, also when it can't
  /// look into it, and doesn't start on a link to nowhere: its keys,
  /// and Core's, are on a disk which isn't mounted.
  #[test]
  fn a_root_directory_which_leads_nowhere_is_told() {
    let dir = test_dir("config_root_directory");
    let new = dir.join("tegu");
    let old = dir.join("komodo");
    let note = |root: &Path| other_root_note(root, [&new, &old]);
    assert_eq!(note(&new), None);
    check_root_directory(&new).unwrap();

    std::os::unix::fs::symlink(dir.join("disk"), &old).unwrap();
    let (level, told) = note(&new).unwrap();
    assert_eq!(level, Level::WARN);
    assert!(told.contains("komodo"), "{told}");
    assert!(told.contains("may be keys"), "{told}");
    let e = check_root_directory(&old).unwrap_err().to_string();
    assert!(e.contains("komodo"), "{e}");
    assert!(e.contains("mounted"), "{e}");

    std::fs::create_dir(dir.join("disk")).unwrap();
    check_root_directory(&old).unwrap();
    assert!(note(&new).unwrap().1.contains("holds no keys"));
    std::fs::create_dir(old.join("keys")).unwrap();
    let (level, told) = note(&new).unwrap();
    assert!(told.contains("There are keys"), "{told}");
    // Only the keys of Core: no other agent's identity.
    assert_eq!(level, Level::INFO);
    let key = old.join("keys/periphery.key");
    std::fs::write(&key, "").unwrap();
    assert_eq!(note(&new).unwrap(), (Level::WARN, told.clone()));
    // A link to itself can't be looked at, by root neither.
    std::fs::remove_file(&key).unwrap();
    std::os::unix::fs::symlink(&key, &key).unwrap();
    assert_eq!(note(&new).unwrap(), (Level::WARN, told));
    assert_eq!(note(&dir.join("another")), None);
  }

  /// mogh_pki's key subcommands say nothing of what the keys are
  /// for: `periphery key` says they are Core - agent keys.
  #[test]
  fn key_help_names_core_periphery_keys() {
    use clap::CommandFactory as _;
    let cli = CliArgs::command();
    let key = cli.find_subcommand("key").unwrap();
    let about = key.get_about().unwrap().to_string();
    assert!(about.contains("Core - agent"), "{about}");
  }

  /// `periphery key compute` reads the private key from stdin (`-`,
  /// the default) or a key file (`file:<path>`), as its help says:
  /// the key itself as the argument is refused (mogh_pki 4.1, D-L13;
  /// it was used, visible in the process list and the shell
  /// history), the error naming no part of it.
  #[tokio::test]
  async fn key_compute_refuses_the_key_on_the_command_line() {
    use clap::CommandFactory as _;
    use tegu_client::entities::config::periphery::Command;
    let cli = CliArgs::command();
    let compute = cli
      .find_subcommand("key")
      .and_then(|key| key.find_subcommand("compute"))
      .unwrap();
    let help = compute
      .get_arguments()
      .find(|arg| arg.get_id() == "private_key")
      .and_then(|arg| arg.get_help())
      .unwrap()
      .to_string();
    for says in ["`-`", "stdin", "`file:", "refused"] {
      assert!(help.contains(says), "{help}");
    }
    let compute = async |argument: &str| {
      let args = CliArgs::parse_from([
        "periphery",
        "key",
        "compute",
        argument,
      ]);
      let Some(Command::Key { command }) = &args.command else {
        unreachable!()
      };
      mogh_pki::cli::handle(command, mogh_pki::PkiKind::Mutual).await
    };
    let keys =
      mogh_pki::EncodedKeyPair::generate(mogh_pki::PkiKind::Mutual)
        .unwrap();
    let e = compute(keys.private.as_str()).await.unwrap_err();
    let e = format!("{e:#} | {e:?}");
    assert!(e.contains("isn't taken on the command line"), "{e}");
    assert!(!e.contains(keys.private.as_str()), "{e}");
    let dir = test_dir("config_key_compute");
    let file = dir.join("periphery.key");
    std::fs::write(&file, keys.private.as_str()).unwrap();
    compute(&format!("file:{}", file.display())).await.unwrap();
  }

  /// The loader redacts values from parse errors, as they may be
  /// secrets: the 'allowed_ips' entry which isn't one stays named.
  #[test]
  fn invalid_allowed_ips_entries_are_named() {
    let e = mogh_config::deserialize_final::<PeripheryConfig>(
      &serde_json::json!({ "allowed_ips": ["10.0.0.1", "192.168.1.*"] }),
    )
    .err()
    .unwrap();
    assert!(e.to_string().contains("'192.168.1.*'"), "{e}");
    // From an env file source: a comma separated string.
    let e = mogh_config::deserialize_final::<PeripheryConfig>(
      &serde_json::json!({ "allowed_ips": "10.0.0.1, localhost" }),
    )
    .err()
    .unwrap();
    assert!(e.to_string().contains("'localhost'"), "{e}");
    let config = mogh_config::deserialize_final::<PeripheryConfig>(
      &serde_json::json!({ "allowed_ips": "10.0.0.1, 10.0.0.0/8" }),
    )
    .unwrap();
    assert_eq!(config.allowed_ips.networks().len(), 2);
  }

  /// KD1-12: the agent's traces export as "Periphery" when the config
  /// sets no service name (eg. no config file), and as the name set
  /// otherwise. The scope name keeps the app's default.
  #[test]
  fn the_opentelemetry_service_name_defaults_to_periphery() {
    use mogh_logger::LogConfig as _;
    let args = CliArgs::parse_from(["periphery"]);
    let service_name = |vars: Vec<(&str, &str)>| {
      let vars = vars
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
      let (config, _) = load_periphery_config(&args, vars).unwrap();
      let logging = config
        .logging
        .with_app(tegu_client::entities::logger::LOG_APP);
      (
        logging.opentelemetry_service_name(),
        logging.opentelemetry_scope_name(),
      )
    };
    assert_eq!(
      service_name(Vec::new()),
      (String::from("Periphery"), String::from("Tegu"))
    );
    assert_eq!(
      service_name(vec![(
        "PERIPHERY_LOGGING_OPENTELEMETRY_SERVICE_NAME",
        " "
      )])
      .0,
      "Periphery"
    );
    assert_eq!(
      service_name(vec![(
        "PERIPHERY_LOGGING_OPENTELEMETRY_SERVICE_NAME",
        "edge-1"
      )])
      .0,
      "edge-1"
    );
  }

  /// A config file which doesn't load keeps the agent from starting
  /// (a duplicated key after uncommenting the example), rather than
  /// the agent starting without its settings. The error names the
  /// file, never a value in it.
  #[test]
  fn a_periphery_config_file_which_does_not_parse_fails_the_load() {
    let dir = test_dir("config_does_not_parse");
    let file = dir.join("periphery.config.toml");
    let args = CliArgs::parse_from(["periphery"]);
    let loader = loader_env()
      .read_vars(Vec::<(OsString, OsString)>::new())
      .unwrap();
    let env = env::periphery_env_source()
      .with_vars(Vec::<(&str, &str)>::new());
    std::fs::write(
      &file,
      "core_address = \"wss://tegu.example.com\"\nallowed_ips = [\"10.0.0.1\"]",
    )
    .unwrap();
    let config =
      load_config_files(&[&file], &[], &args, &loader, &env)
        .unwrap()
        .config;
    assert_eq!(config.allowed_ips.networks().len(), 1);
    for keyword in [[].as_slice(), ["*config.*"].as_slice()] {
      let paths = if keyword.is_empty() {
        [file.as_path()]
      } else {
        [&*dir]
      };
      std::fs::write(
        &file,
        "core_address = \"wss://hunter2\"\ncore_address = \"wss://other\"",
      )
      .unwrap();
      let e =
        load_config_files(&paths, keyword, &args, &loader, &env)
          .unwrap_err()
          .to_string();
      assert!(e.contains(&file.display().to_string()), "{e}");
      assert!(!e.contains("hunter2"), "{e}");
    }
  }
}
