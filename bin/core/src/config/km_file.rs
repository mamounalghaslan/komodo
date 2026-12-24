//! The backup settings of a `komodo.cli.*` file. `km`, which took the
//! nightly backup before Core did, also read them there, so an install
//! which set them only there keeps its folder and its count: a default
//! in their place would prune backups it was told to keep. Core takes
//! these two keys from such a file and nothing else, as the last
//! fallback before the defaults.

use std::{
  ffi::OsString,
  path::{Path, PathBuf},
};

use anyhow::{Context as _, anyhow};
use mogh_config::{ConfigLoader, EnvSource, LoaderSettings};
use serde::Deserialize;
use serde_json::{Map, Value};
use tegu_client::entities::config::core::CoreConfig;

use super::INCLUDE_FILE_NAME;

const KEYS: [&str; 2] = ["backups_folder", "max_backups"];

/// The files of a folder `km` took as its own.
const KM_KEYWORDS: [&str; 1] = ["*komodo.cli*.*"];

#[derive(Deserialize)]
struct BackupKeys {
  backups_folder: Option<PathBuf>,
  max_backups: Option<u16>,
}

/// Sets the backup settings which neither Core's config files
/// (`core_paths`) nor the environment give from the `komodo.cli.*`
/// files, and returns what to tell the admin about it. When such a
/// file (or one of Core's, read again here) can't be read and neither
/// of those sets `max_backups`, pruning is switched off
/// (`max_backups` 0): the count the file may hold is unknown.
pub(super) fn apply(
  config: &mut CoreConfig,
  core_paths: &[&Path],
  core_keywords: &[&str],
  loader: &LoaderSettings,
  env: &EnvSource,
  vars: &[(OsString, OsString)],
) -> Option<String> {
  match read(core_paths, core_keywords, loader, env, vars) {
    Ok(None) => None,
    Ok(Some((keys, from))) => {
      let mut taken = Vec::new();
      if let Some(folder) = keys.backups_folder {
        taken.push(format!("backups_folder = {folder:?}"));
        config.backups_folder = folder;
      }
      if let Some(max_backups) = keys.max_backups {
        taken.push(format!("max_backups = {max_backups}"));
        config.max_backups = max_backups;
      }
      (!taken.is_empty()).then(|| {
        format!(
          "Took {} from the komodo.cli files of {from:?}. Move these settings into Core's config, `km` and its files are gone.",
          taken.join(" and ")
        )
      })
    }
    Err(e) => {
      // Asked again here: the error may have come before [read] got
      // to Core's own settings.
      let set = core_set(core_paths, core_keywords, loader, env)
        .is_ok_and(|set| set.contains_key("max_backups"));
      Some(if set {
        format!(
          "A komodo.cli file may set the backup settings, but it can't be read. Old backups are pruned by the max_backups set ({}), fix or remove the file | {e:#}",
          config.max_backups
        )
      } else {
        config.max_backups = 0;
        format!(
          "Old backups are not pruned: a komodo.cli file may set the backup settings, but it can't be read. Set 'max_backups' in Core's config, or fix the file | {e:#}"
        )
      })
    }
  }
}

/// The keys to take from the `komodo.cli.*` files, and those files.
fn read(
  core_paths: &[&Path],
  core_keywords: &[&str],
  loader: &LoaderSettings,
  env: &EnvSource,
  vars: &[(OsString, OsString)],
) -> anyhow::Result<Option<(BackupKeys, Vec<PathBuf>)>> {
  let var = |name: &str| {
    vars
      .iter()
      .find(|(key, value)| {
        key.to_string_lossy().eq_ignore_ascii_case(name)
          && !value.to_string_lossy().trim().is_empty()
      })
      .map(|(_, value)| value.to_string_lossy().into_owned())
  };
  let files = km_files(core_paths, &var)?;
  if files.is_empty() {
    return Ok(None);
  }

  // What Core's own files and the environment set stays.
  let set = core_set(core_paths, core_keywords, loader, env)?;
  if KEYS.iter().all(|key| set.contains_key(*key)) {
    return Ok(None);
  }

  let paths = files.iter().map(PathBuf::as_path).collect::<Vec<_>>();
  let mut table = ConfigLoader {
    paths: &paths,
    match_wildcards: &KM_KEYWORDS,
    include_file_name: ".kminclude",
    merge_nested: true,
    extend_array: true,
    debug_print: false,
  }
  .load::<Map<String, Value>>()?;
  apply_profile(&mut table, var("TEGU_CLI_DEFAULT_PROFILE"))?;
  table.retain(|key, _| {
    KEYS.contains(&key.as_str()) && !set.contains_key(key)
  });
  let keys = mogh_config::deserialize_final(&Value::Object(table))
    .with_context(|| format!("Failed to parse {files:?}"))?;
  Ok(Some((keys, files)))
}

/// What Core's config files and the environment set.
fn core_set(
  core_paths: &[&Path],
  core_keywords: &[&str],
  loader: &LoaderSettings,
  env: &EnvSource,
) -> anyhow::Result<Map<String, Value>> {
  Ok(
    ConfigLoader {
      paths: core_paths,
      match_wildcards: core_keywords,
      include_file_name: INCLUDE_FILE_NAME,
      merge_nested: loader.merge_nested_config,
      extend_array: loader.extend_config_arrays,
      debug_print: false,
    }
    .load_with_env(env)?,
  )
}

/// The files, and the folders holding `komodo.cli.*` files, where `km`
/// looked: the folders of Core's config, then its own
/// (`KOMODO_CLI_CONFIG_PATHS`, which [super::env::rename_old_variables]
/// turned into `TEGU_CLI_CONFIG_PATHS` as every old name, else
/// `/config` as Core's image set it, and its defaults), later ones
/// overriding.
fn km_files(
  core_paths: &[&Path],
  var: &impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Vec<PathBuf>> {
  let own = var("TEGU_CLI_CONFIG_PATHS")
    .or_else(|| var("TEGU_CLI_CONFIG_PATH"));
  let own = match own {
    Some(paths) => paths
      .split(',')
      .map(str::trim)
      .filter(|path| !path.is_empty())
      .map(PathBuf::from)
      .collect::<Vec<_>>(),
    None => [Some(PathBuf::from("/config"))]
      .into_iter()
      .chain([
        var("HOME")
          .map(|home| PathBuf::from(home).join(".config/komodo")),
        Some(PathBuf::from(".")),
      ])
      .flatten()
      .collect(),
  };
  // A file of Core's own paths is Core's config, not one of km's.
  let core_folders = core_paths
    .iter()
    .filter(|path| !path.is_file())
    .map(|path| (path.to_path_buf(), false));
  let paths =
    core_folders.chain(own.into_iter().map(|path| (path, true)));

  let mut files = Vec::new();
  for (path, of_km) in paths {
    let metadata = match std::fs::metadata(&path) {
      Ok(metadata) => metadata,
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
      Err(e) => {
        return Err(anyhow!("Failed to look into {path:?} | {e}"));
      }
    };
    let has_one = if metadata.is_dir() {
      let entries = std::fs::read_dir(&path)
        .with_context(|| format!("Failed to read folder {path:?}"))?;
      let mut has_one = false;
      for entry in entries {
        let entry = entry.with_context(|| {
          format!("Failed to read folder {path:?}")
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // [KM_KEYWORDS], or includes from elsewhere. The folder
        // goes to the loader, which picks its files as `km` did.
        has_one |= name == ".kminclude"
          || name
            .split_once("komodo.cli")
            .is_some_and(|(_, rest)| rest.contains('.'));
      }
      has_one
    } else {
      of_km
    };
    if has_one {
      // Given twice, the later place counts.
      files.retain(|other| *other != path);
      files.push(path);
    }
  }
  Ok(files)
}

/// Lays the backup keys of the default profile over the table's own,
/// as `km` did when its command named no profile.
fn apply_profile(
  table: &mut Map<String, Value>,
  from_env: Option<String>,
) -> anyhow::Result<()> {
  let Some(name) = from_env.or_else(|| {
    ["default_profile", "default"]
      .iter()
      .find_map(|key| table.get(*key)?.as_str())
      .map(str::to_string)
  }) else {
    return Ok(());
  };
  if name.is_empty() {
    return Ok(());
  }
  let is_name = |value: &Value| match value {
    Value::String(value) => {
      value.split(',').any(|alias| alias.trim() == name)
    }
    Value::Array(values) => {
      values.iter().any(|value| value.as_str() == Some(&name))
    }
    _ => false,
  };
  let profile = table
    .get("profile")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_object)
    .find(|profile| {
      [
        "config_profile",
        "name",
        "config_aliases",
        "aliases",
        "alias",
      ]
      .iter()
      .filter_map(|key| profile.get(*key))
      .any(is_name)
    })
    .with_context(|| {
      format!("The komodo.cli files have no profile '{name}'")
    })?
    .clone();
  for key in KEYS {
    if let Some(value) = profile.get(key) {
      table.insert(key.to_string(), value.clone());
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::config::load_core_config;

  struct TestDir(PathBuf);

  impl TestDir {
    fn new(name: &str) -> TestDir {
      let path = std::env::temp_dir().join(format!(
        "tegu_core_km_file_test_{}_{name}",
        std::process::id()
      ));
      let _ = std::fs::remove_dir_all(&path);
      std::fs::create_dir_all(&path).unwrap();
      TestDir(path)
    }

    fn write(&self, file: &str, contents: &str) {
      std::fs::write(self.0.join(file), contents).unwrap();
    }

    /// Core's config as the image lays it out: the bundled default
    /// and the files of this folder, with `vars` set.
    fn load(
      &self,
      vars: &[(&str, &str)],
    ) -> (PathBuf, u16, Option<String>) {
      self.write(
        ".default.config.toml",
        include_str!("../../../../config/core.config.toml"),
      );
      let mut env = vec![(
        OsString::from("TEGU_CONFIG_PATHS"),
        OsString::from(&self.0),
      )];
      env.extend(vars.iter().map(|(name, value)| {
        (OsString::from(name), OsString::from(value))
      }));
      let (config, _, note) = load_core_config(env).unwrap();
      (config.backups_folder, config.max_backups, note)
    }
  }

  impl Drop for TestDir {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.0);
    }
  }

  /// The new variable, the old one, Core's config file, the
  /// komodo.cli file, the default.
  #[test]
  fn backup_settings_come_from_the_first_source_which_has_them() {
    let dir = TestDir::new("order");
    let (folder, max, note) = dir.load(&[]);
    assert_eq!((folder, max), (PathBuf::from("/backups"), 14));
    assert_eq!(note, None);

    dir.write(
      "komodo.cli.toml",
      "backups_folder = \"/km\"\nmax_backups = 100\nhost = \"x\"\n",
    );
    let (folder, max, note) = dir.load(&[]);
    assert_eq!((folder, max), (PathBuf::from("/km"), 100));
    let note = note.unwrap();
    assert!(note.contains("komodo.cli files"), "{note}");
    assert!(note.contains("Core's config"), "{note}");

    dir.write("config.toml", "max_backups = 30\n");
    let (folder, max, _) = dir.load(&[]);
    assert_eq!((folder, max), (PathBuf::from("/km"), 30));

    let old = [("KOMODO_CLI_MAX_BACKUPS", "3")];
    assert_eq!(dir.load(&old).1, 3);
    let both = [
      ("KOMODO_CLI_MAX_BACKUPS", "3"),
      ("TEGU_MAX_BACKUPS", "5"),
      ("TEGU_BACKUPS_FOLDER", "/new"),
    ];
    let (folder, max, note) = dir.load(&both);
    assert_eq!((folder, max), (PathBuf::from("/new"), 5));
    assert_eq!(note, None);
  }

  /// 0 (keep everything) is honoured, as is the default profile and
  /// a folder of its own named by KOMODO_CLI_CONFIG_PATHS.
  #[test]
  fn the_km_file_is_read_as_km_read_it() {
    let dir = TestDir::new("zero");
    dir.write("komodo.cli.toml", "max_backups = 0\n");
    assert_eq!(dir.load(&[]).1, 0);
    dir.write(
      "komodo.cli.toml",
      "default_profile = \"a\"\nmax_backups = 2\n[[profile]]\nname = \"a\"\nmax_backups = 50\n",
    );
    assert_eq!(dir.load(&[]).1, 50);

    let own = TestDir::new("own_folder");
    own.write("settings.toml", "max_backups = 70\n");
    let file = own.0.join("settings.toml").display().to_string();
    std::fs::remove_file(dir.0.join("komodo.cli.toml")).unwrap();
    let paths = [("KOMODO_CLI_CONFIG_PATHS", file.as_str())];
    assert_eq!(dir.load(&paths).1, 70);
  }

  /// The settings of `km` go by the rule of all others: the new name
  /// counts, and the old one is named.
  #[test]
  fn the_new_name_of_a_km_setting_counts() {
    use crate::config::env::rename_old_variables;
    let dir = TestDir::new("km_names");
    let write = |file: &str, contents: &str| {
      dir.write(file, contents);
      dir.0.join(file).display().to_string()
    };
    let new = write(
      "new.toml",
      "[[profile]]\nname = \"a\"\nmax_backups = 50\n[[profile]]\nname = \"b\"\nmax_backups = 60\n",
    );
    let old = write("old.toml", "max_backups = 70\n");
    let core = TestDir::new("km_names_core");
    let check = |vars: &[(&str, &str)], max: u16, names: &[&str]| {
      for reversed in [false, true] {
        let mut vars = vars.to_vec();
        if reversed {
          vars.reverse();
        }
        assert_eq!(core.load(&vars).1, max, "{vars:?}");
        let (_, ignored) = rename_old_variables(
          vars
            .iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect(),
        );
        assert_eq!(ignored, names, "{vars:?}");
      }
    };
    let profile = ("TEGU_CLI_DEFAULT_PROFILE", "a");
    for name in ["KOMODO_CLI_CONFIG_PATHS", "KOMODO_CLI_CONFIG_PATH"]
    {
      check(&[(name, &old)], 70, &[]);
      for new_name in
        ["TEGU_CLI_CONFIG_PATHS", "TEGU_CLI_CONFIG_PATH"]
      {
        check(
          &[(new_name, &new), profile, (name, &old)],
          50,
          &[name],
        );
        check(&[(new_name, ""), (name, &old)], 70, &[]);
      }
    }
    check(
      &[
        ("TEGU_CLI_CONFIG_PATHS", &new),
        profile,
        ("KOMODO_CLI_DEFAULT_PROFILE", "b"),
      ],
      50,
      &["KOMODO_CLI_DEFAULT_PROFILE"],
    );
    // `km` read no `_FILE` of these: one doesn't hide the old name.
    check(
      &[
        ("TEGU_CLI_CONFIG_PATHS_FILE", &new),
        ("KOMODO_CLI_CONFIG_PATHS", &old),
      ],
      70,
      &[],
    );
  }

  /// Pruning stops only while nothing else sets the count: a count
  /// set by Core's config or the environment is kept, so doing what
  /// the warning says turns pruning back on.
  #[test]
  fn a_km_file_which_cannot_be_read_stops_pruning() {
    let dir = TestDir::new("broken");
    dir.write("file", "");
    // Looking below a file fails, and not with "not found".
    let below_a_file = dir.0.join("file/x").display().to_string();
    let paths = ("KOMODO_CLI_CONFIG_PATHS", below_a_file.as_str());
    // The file, a variable, and whether it is still in the way once
    // the count is set: a value of the wrong type is then never read.
    let cases = [
      ("max_backups = [", None, true),
      ("max_backups = \"hunter2\"", None, false),
      ("default_profile = \"gone\"", None, true),
      ("", Some(paths), true),
    ];
    for (contents, var, fails_when_set) in cases {
      dir.write("komodo.cli.toml", contents);
      let load = |set: &[(&str, &str)]| {
        let vars = var.iter().chain(set).copied().collect::<Vec<_>>();
        let (folder, max, note) = dir.load(&vars);
        assert_eq!(folder, PathBuf::from("/backups"));
        assert!(!format!("{note:?}").contains("hunter2"), "{note:?}");
        (max, note)
      };
      let kept = |(max, note): (u16, Option<String>), count: u16| {
        assert_eq!(max, count, "{contents} {var:?}");
        assert_eq!(note.is_some(), fails_when_set, "{note:?}");
        if let Some(note) = note {
          assert!(note.contains("can't be read"), "{note}");
          assert!(!note.contains("not pruned"), "{note}");
        }
      };

      // Nothing sets it: unknown, so nothing is pruned.
      let (max, note) = load(&[]);
      assert_eq!(max, 0, "{contents} {var:?}");
      let note = note.unwrap();
      assert!(note.contains("not pruned"), "{note}");

      for name in ["TEGU_MAX_BACKUPS", "KOMODO_CLI_MAX_BACKUPS"] {
        kept(load(&[(name, "5")]), 5);
      }
      dir.write("config.toml", "max_backups = 30\n");
      kept(load(&[]), 30);
      std::fs::remove_file(dir.0.join("config.toml")).unwrap();
    }
  }
}
