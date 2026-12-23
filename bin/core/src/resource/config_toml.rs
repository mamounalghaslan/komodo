//! The config of a resource as its Updates quote it: before and after
//! a change, and what a delete removed. In TOML, like the Updates of
//! older versions, but not in the same text: those also give the tags
//! and the template flag, and some of the config under other names.

use anyhow::Context;
use indexmap::IndexMap;
use komodo_client::entities::ResourceTarget;
use partial_derive2::PartialDiff;
use serde_json::Value;

use crate::{
  helpers::all_resources::AllResourcesById,
  state::all_resources_cache,
};

use super::{CachedResource, KomodoResource, secrets::redact_config};

const TOML_OPTIONS: toml_pretty::Options = toml_pretty::Options {
  tab: "  ",
  skip_empty_string: true,
  skip_empty_object: true,
  max_inline_array_length: 30,
  inline_array: false,
};

/// The name and description of the `resource` (its config contents
/// opened), and the config fields which differ from the defaults,
/// with the secrets redacted.
pub async fn config_toml<T: KomodoResource>(
  resource: &CachedResource<T>,
) -> anyhow::Result<String> {
  let mut config = resource.config.clone();
  redact_config::<T>(&mut config);
  let config = T::Config::default().minimize_partial(config.into());
  // Through a string, which keeps the order of the fields.
  let mut config: IndexMap<String, Value> =
    serde_json::from_str(&serde_json::to_string(&config)?)?;
  name_targets(&all_resources_cache().load(), &mut config);

  let header = T::resource_type().toml_header();
  let meta = toml_pretty::to_string(
    &IndexMap::from([
      ("name", &resource.name),
      ("description", &resource.description),
    ]),
    TOML_OPTIONS,
  )
  .context("Failed to serialize the resource to TOML")?;
  let config = toml_pretty::to_string(&config, TOML_OPTIONS)
    .context("Failed to serialize the resource config to TOML")?;
  Ok(format!("[[{header}]]\n{meta}\n[{header}.config]\n{config}"))
}

/// Shows the resources an Alerter filters by with their names rather
/// than their ids. One which no longer exists keeps its id.
fn name_targets(
  all: &AllResourcesById,
  config: &mut IndexMap<String, Value>,
) {
  for field in ["resources", "except_resources"] {
    let Some(Value::Array(targets)) = config.get_mut(field) else {
      continue;
    };
    for target in targets {
      let name =
        serde_json::from_value::<ResourceTarget>(target.clone())
          .ok()
          .and_then(|target| all.name_of(&target));
      if let Some(name) = name {
        target["id"] = Value::from(name);
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::{
    alerter::{
      Alerter, AlerterConfig, AlerterEndpoint, SlackAlerterEndpoint,
    },
    build::{Build, BuildConfig},
    resource::Resource,
    server::{Server, ServerConfig},
  };

  use super::*;

  #[tokio::test]
  async fn only_what_was_set_is_quoted() {
    let server = Server {
      name: String::from("gpu-01"),
      description: String::from("In the basement"),
      config: ServerConfig {
        address: String::from("https://10.0.0.7:8120"),
        ..Default::default()
      },
      ..Default::default()
    };
    assert_eq!(
      config_toml::<Server>(&server).await.unwrap(),
      "[[server]]\nname = \"gpu-01\"\ndescription = \"In the basement\"\n\
      [server.config]\naddress = \"https://10.0.0.7:8120\""
    );
  }

  #[tokio::test]
  async fn secrets_are_redacted() {
    let alerter = Alerter {
      name: String::from("ops"),
      config: AlerterConfig {
        endpoint: AlerterEndpoint::Slack(SlackAlerterEndpoint {
          url: String::from("https://hooks.example.com/hunter2"),
        }),
        ..Default::default()
      },
      ..Default::default()
    };
    let toml = config_toml::<Alerter>(&alerter).await.unwrap();
    assert!(toml.contains("Slack"), "{toml}");
    assert!(toml.contains(database::encryption::REDACTED), "{toml}");
    assert!(!toml.contains("hunter2"), "{toml}");
  }

  /// The secret args of a Build keep their names, not their values.
  #[tokio::test]
  async fn secret_args_are_redacted() {
    let build = Build {
      name: String::from("api"),
      config: BuildConfig {
        secret_args: String::from("NPM_TOKEN=hunter2\nOTHER=hunter3"),
        ..Default::default()
      },
      ..Default::default()
    };
    let toml = config_toml::<Build>(&build).await.unwrap();
    assert!(toml.contains("secret_args"), "{toml}");
    assert!(toml.contains(database::encryption::REDACTED), "{toml}");
    assert!(!toml.contains("hunter"), "{toml}");
  }

  #[test]
  fn alerter_targets_are_named() {
    let mut all = AllResourcesById::default();
    all.servers.insert(
      String::from("s1"),
      Server {
        id: String::from("s1"),
        name: String::from("prod-1"),
        ..Resource::default()
      },
    );
    let mut config = IndexMap::from([(
      String::from("resources"),
      serde_json::json!([
        { "type": "Server", "id": "s1" },
        { "type": "Server", "id": "gone" },
        { "type": "Procedure", "id": "s1" },
      ]),
    )]);
    name_targets(&all, &mut config);
    assert_eq!(
      config["resources"],
      serde_json::json!([
        { "type": "Server", "id": "prod-1" },
        { "type": "Server", "id": "gone" },
        { "type": "Procedure", "id": "s1" },
      ])
    );
  }
}
