use database::encryption::FieldId;
use database::mungos::mongodb::Collection;
use komodo_client::entities::{
  Operation, ResourceTarget, ResourceTargetVariant,
  alert::{AlertDataVariant, ListedAlertType},
  alerter::{
    Alerter, AlerterConfig, AlerterConfigDiff, AlerterEndpoint,
    AlerterListItem, AlerterListItemInfo, AlerterQuerySpecifics,
    CustomAlerterEndpoint, DiscordAlerterEndpoint,
    NtfyAlerterEndpoint, PartialAlerterConfig,
    PushoverAlerterEndpoint, SlackAlerterEndpoint,
  },
  resource::Resource,
  server::Server,
  update::Update,
};

use crate::{
  encryption::ALERTER_ENDPOINT_URL, helpers::status::bad_request,
  state::db_client,
};

impl super::KomodoResource for Alerter {
  type Config = AlerterConfig;
  type PartialConfig = PartialAlerterConfig;
  type ConfigDiff = AlerterConfigDiff;
  type Info = ();
  type ListItem = AlerterListItem;
  type QuerySpecifics = AlerterQuerySpecifics;

  fn resource_type() -> ResourceTargetVariant {
    ResourceTargetVariant::Alerter
  }

  fn resource_target(id: impl Into<String>) -> ResourceTarget {
    ResourceTarget::Alerter(id.into())
  }

  fn config_secrets(
    config: &mut Self::Config,
  ) -> Vec<(FieldId, &mut String)> {
    vec![(ALERTER_ENDPOINT_URL, endpoint_url(&mut config.endpoint))]
  }

  fn partial_config_secrets(
    config: &mut Self::PartialConfig,
  ) -> Vec<(FieldId, &mut String)> {
    config
      .endpoint
      .iter_mut()
      .map(|endpoint| (ALERTER_ENDPOINT_URL, endpoint_url(endpoint)))
      .collect()
  }

  fn coll() -> &'static Collection<Resource<Self::Config, Self::Info>>
  {
    &db_client().alerters
  }

  async fn to_list_item(
    alerter: Resource<Self::Config, Self::Info>,
  ) -> Self::ListItem {
    AlerterListItem {
      name: alerter.name,
      id: alerter.id,
      resource_type: ResourceTargetVariant::Alerter,
      info: AlerterListItemInfo {
        endpoint_type: alerter.config.endpoint.into(),
        enabled: alerter.config.enabled,
      },
    }
  }

  async fn busy(_id: &String) -> anyhow::Result<bool> {
    Ok(false)
  }

  // CREATE

  fn create_operation() -> Operation {
    Operation::CreateAlerter
  }

  async fn validate_create_config(
    config: &mut Self::PartialConfig,
  ) -> anyhow::Result<()> {
    refuse_unknown_names(config, None)?;
    refuse_bad_address(config, None)?;
    validate_config(config).await
  }

  async fn post_create(
    _created: &Resource<Self::Config, Self::Info>,
    _update: &mut Update,
  ) -> anyhow::Result<()> {
    Ok(())
  }

  // UPDATE

  fn update_operation() -> Operation {
    Operation::UpdateAlerter
  }

  async fn validate_update_config(
    id: &str,
    config: &mut Self::PartialConfig,
  ) -> anyhow::Result<()> {
    let stored = super::get::<Alerter>(id).await?;
    refuse_unknown_names(config, Some(&stored.config))?;
    refuse_bad_address(config, Some(&stored.config))?;
    validate_config(config).await
  }

  async fn post_update(
    _updated: &Self,
    _update: &mut Update,
  ) -> anyhow::Result<()> {
    Ok(())
  }

  // RENAME

  fn rename_operation() -> Operation {
    Operation::RenameAlerter
  }

  // DELETE

  fn delete_operation() -> Operation {
    Operation::DeleteAlerter
  }

  async fn pre_delete(
    _resource: &Resource<Self::Config, Self::Info>,
    _update: &mut Update,
  ) -> anyhow::Result<()> {
    Ok(())
  }

  async fn post_delete(
    resource: &Resource<Self::Config, Self::Info>,
    _update: &mut Update,
  ) -> anyhow::Result<()> {
    // The alerts already queued are still sent,
    // then the queue's task ends.
    crate::alert::forget_alerter(&resource.id);
    Ok(())
  }
}

/// The endpoint url, which may carry credentials (eg. a Slack /
/// Discord webhook url, or Pushover tokens), for every endpoint type.
/// The ntfy email is not a secret.
fn endpoint_url(endpoint: &mut AlerterEndpoint) -> &mut String {
  match endpoint {
    AlerterEndpoint::Custom(CustomAlerterEndpoint { url })
    | AlerterEndpoint::Slack(SlackAlerterEndpoint { url })
    | AlerterEndpoint::Discord(DiscordAlerterEndpoint { url })
    | AlerterEndpoint::Ntfy(NtfyAlerterEndpoint { url, .. })
    | AlerterEndpoint::Pushover(PushoverAlerterEndpoint { url }) => {
      url
    }
  }
}

/// Refuses an endpoint url which can't be sent to, rather than have
/// the first alert fail. Never names it: it may carry credentials.
/// What is stored as it is can stay: a url which can't be decrypted
/// comes back as that.
fn refuse_bad_address(
  config: &mut PartialAlerterConfig,
  stored: Option<&AlerterConfig>,
) -> anyhow::Result<()> {
  let Some(endpoint) = &mut config.endpoint else {
    return Ok(());
  };
  let given = endpoint_url(endpoint);
  if stored.is_some_and(|stored| {
    endpoint_url(&mut stored.endpoint.clone()) == given
  }) {
    return Ok(());
  }
  let usable = url::Url::parse(given).is_ok_and(|url| {
    matches!(url.scheme(), "http" | "https") && url.has_host()
  });
  if usable {
    Ok(())
  } else {
    Err(bad_request(
      "This is not a web address: it has to start with http:// or https://",
    ))
  }
}

/// Refuses a resource type or alert kind Core doesn't have (eg. a
/// typo, which would leave the Alerter silently sending nothing),
/// except an entry the Alerter already stores: one of a removed type
/// stays, and the UI sends the stored lists back on save.
fn refuse_unknown_names(
  config: &PartialAlerterConfig,
  stored: Option<&AlerterConfig>,
) -> anyhow::Result<()> {
  for (targets, stored) in [
    (&config.resources, stored.map(|s| &s.resources)),
    (
      &config.except_resources,
      stored.map(|s| &s.except_resources),
    ),
  ] {
    for target in targets.iter().flatten() {
      if let ResourceTarget::Removed { r#type, .. } = target
        && !stored.is_some_and(|stored| stored.contains(target))
      {
        return Err(bad_request(format!(
          "Unknown resource type: {type}",
          type = r#type
        )));
      }
    }
  }
  for listed in config.alert_types.iter().flatten() {
    let name = match listed {
      ListedAlertType::Removed(name) => name.as_str(),
      ListedAlertType::Kind(AlertDataVariant::Removed) => "Removed",
      ListedAlertType::Kind(_) => continue,
    };
    if !stored.is_some_and(|s| s.alert_types.contains(listed)) {
      return Err(bad_request(format!("Unknown alert type: {name}")));
    }
  }
  Ok(())
}

/// The alert resource filters are matched against alert targets by id,
/// but may be given by name. Resolve them to ids.
#[instrument("ValidateAlerterConfig", skip_all)]
async fn validate_config(
  config: &mut PartialAlerterConfig,
) -> anyhow::Result<()> {
  if let Some(windows) = &config.maintenance_windows {
    crate::helpers::maintenance::validate_maintenance_windows(
      windows,
    )?;
  }
  if let Some(resources) = &mut config.resources {
    resolve_targets(resources).await?;
  }
  if let Some(resources) = &mut config.except_resources {
    resolve_targets(resources).await?;
  }
  Ok(())
}

/// Resolves the targets to their ids. Fails for one which doesn't
/// exist.
async fn resolve_targets(
  targets: &mut [ResourceTarget],
) -> anyhow::Result<()> {
  for target in targets {
    macro_rules! resolve_target_id {
      ($(($Variant:ident, $Type:ty)),* $(,)?) => {
        match target {
          $(
            ResourceTarget::$Variant(id) => {
              *id = super::get::<$Type>(id)
              .await?
              .id;
            }
          )*
          ResourceTarget::System(_)
          | ResourceTarget::Removed { .. } => {}
        }
      };
    }
    // New resource types need to be added here manually.
    resolve_target_id!((Server, Server), (Alerter, Alerter),);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_address_which_is_no_url_is_refused() {
    let config = |url: &str| PartialAlerterConfig {
      endpoint: Some(AlerterEndpoint::Slack(SlackAlerterEndpoint {
        url: url.to_string(),
      })),
      ..Default::default()
    };
    for url in [
      "https://hooks.example.com/services/T0/B0/X?a=b",
      "http://localhost:7000",
      "http://user:pass@10.0.0.1/topic",
    ] {
      refuse_bad_address(&mut config(url), None).unwrap();
    }
    for url in [
      "",
      "SECRET",
      "hooks.example.com/SECRET",
      "ftp://a/SECRET",
      "http://",
    ] {
      let error = refuse_bad_address(&mut config(url), None)
        .unwrap_err()
        .to_string();
      assert!(error.contains("not a web address"), "{error}");
      assert!(!error.contains("SECRET"), "{error}");
    }
    // Nothing about the endpoint is saved.
    refuse_bad_address(&mut Default::default(), None).unwrap();
    // The stored one stays, eg. sealed with a key which was lost.
    let stored = AlerterConfig {
      endpoint: config("sealed").endpoint.unwrap(),
      ..Default::default()
    };
    refuse_bad_address(&mut config("sealed"), Some(&stored)).unwrap();
    assert!(
      refuse_bad_address(&mut config("other"), Some(&stored))
        .is_err()
    );
  }

  #[test]
  fn unknown_names_are_refused_unless_already_stored() {
    let target = |r#type: &str| ResourceTarget::Removed {
      r#type: r#type.to_string(),
      id: String::from("w1"),
    };
    let kind =
      |name: &str| ListedAlertType::Removed(name.to_string());
    let stored = AlerterConfig {
      resources: vec![target("Widget")],
      except_resources: vec![target("Widget")],
      alert_types: vec![kind("WidgetBroke")],
      ..Default::default()
    };
    let kept = PartialAlerterConfig {
      resources: Some(vec![target("Widget")]),
      except_resources: Some(vec![target("Widget")]),
      alert_types: Some(vec![
        kind("WidgetBroke"),
        AlertDataVariant::ServerDisk.into(),
      ]),
      ..Default::default()
    };
    refuse_unknown_names(&kept, Some(&stored)).unwrap();
    // A new Alerter stores nothing yet.
    assert!(refuse_unknown_names(&kept, None).is_err());
    let resources = |targets| PartialAlerterConfig {
      resources: Some(targets),
      ..Default::default()
    };
    let except = |targets| PartialAlerterConfig {
      except_resources: Some(targets),
      ..Default::default()
    };
    let kinds = |kinds| PartialAlerterConfig {
      alert_types: Some(kinds),
      ..Default::default()
    };
    for (config, name) in [
      (resources(vec![target("Widget"), target("Stak")]), "Stak"),
      (except(vec![target("Stak")]), "Stak"),
      (kinds(vec![kind("ServrDisk")]), "ServrDisk"),
      (kinds(vec![AlertDataVariant::Removed.into()]), "Removed"),
    ] {
      let error = refuse_unknown_names(&config, Some(&stored))
        .unwrap_err()
        .to_string();
      assert!(error.contains(name), "{error}");
    }
  }
}
