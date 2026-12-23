//! The secrets embedded in resource configs (alerter endpoint urls),
//! which are stored encrypted.
//! Each resource type lists them with
//! [KomodoResource::config_secrets] /
//! [KomodoResource::partial_config_secrets].
//!
//! The secrets stay encrypted in every resource read from the
//! database. Code which needs the plaintext (sending alerts) decrypts
//! the one value it needs, and api responses are opened.
//!
//! A redacted secret ([REDACTED]) sent back in a config means
//! "unchanged": updates restore the current value in its place,
//! and creates clear it.

use database::encryption::{FieldId, REDACTED};
use komodo_client::entities::resource::Resource;
use zeroize::Zeroizing;

use crate::encryption;

use super::KomodoResource;

/// Encrypts the secrets of a config before it is written.
pub fn seal_config<T: KomodoResource>(
  id: &str,
  config: &mut T::Config,
) -> anyhow::Result<()> {
  seal_all(id, T::config_secrets(config))
}

/// Encrypts the secrets present in a partial
/// config before it is written.
pub fn seal_partial_config<T: KomodoResource>(
  id: &str,
  config: &mut T::PartialConfig,
) -> anyhow::Result<()> {
  seal_all(id, T::partial_config_secrets(config))
}

fn seal_all(
  id: &str,
  secrets: Vec<(FieldId, &mut String)>,
) -> anyhow::Result<()> {
  for (field, value) in secrets {
    let plaintext: Zeroizing<String> =
      Zeroizing::new(std::mem::take(value));
    *value = encryption::seal(&plaintext, field, id)?;
  }
  Ok(())
}

/// Decrypts the secrets of a config read from the database.
/// A secret which fails to decrypt is logged and left as
/// stored, so it still compares equal to itself: a diff or
/// redacted restore against it leaves the stored value
/// untouched, while a new value replaces it.
pub fn open_config<T: KomodoResource>(
  id: &str,
  config: &mut T::Config,
) {
  for (field, value) in T::config_secrets(config) {
    match encryption::open(value, field, id) {
      Ok(plaintext) => *value = plaintext.to_string(),
      Err(e) => {
        warn!(
          "{} {id} | Secret failed to decrypt, left encrypted | {e:#}",
          field.entity
        )
      }
    }
  }
}

/// Decrypts the secrets of a resource read from the database, for an
/// api response. A secret which fails to decrypt is logged and
/// redacted.
pub fn open_or_redact<T: KomodoResource>(
  resource: &mut Resource<T::Config, T::Info>,
) {
  let id = &resource.id;
  for (field, value) in T::config_secrets(&mut resource.config) {
    match encryption::open(value, field, id) {
      Ok(plaintext) => *value = plaintext.to_string(),
      Err(e) => {
        warn!(
          "{} {id} | Secret failed to decrypt, redacted | {e:#}",
          field.entity
        );
        *value = REDACTED.to_string();
      }
    }
  }
}

/// [open_or_redact] for each of `resources`.
pub fn open_or_redact_list<T: KomodoResource>(
  resources: &mut [Resource<T::Config, T::Info>],
) {
  resources.iter_mut().for_each(open_or_redact::<T>);
}

/// Replaces the non empty secrets with [REDACTED].
pub fn redact_config<T: KomodoResource>(config: &mut T::Config) {
  for (_, value) in T::config_secrets(config) {
    redact(value);
  }
}

/// Replaces the non empty secrets present in a partial config with
/// [REDACTED].
pub fn redact_partial_config<T: KomodoResource>(
  config: &mut T::PartialConfig,
) {
  for (_, value) in T::partial_config_secrets(config) {
    redact(value);
  }
}

fn redact(value: &mut String) {
  if !value.is_empty() {
    *value = REDACTED.to_string();
  }
}

/// The partial config as JSON with its secrets redacted,
/// eg. for tracing fields.
pub fn redacted_partial_json<T: KomodoResource>(
  config: &T::PartialConfig,
) -> String {
  let mut config = config.clone();
  redact_partial_config::<T>(&mut config);
  serde_json::to_string(&config).unwrap_or_default()
}

/// Clears [REDACTED] secrets, which carry no value for a new resource
/// (eg. copied from one whose secret fails to decrypt).
pub fn clear_redacted_partial<T: KomodoResource>(
  config: &mut T::PartialConfig,
) {
  for (_, value) in T::partial_config_secrets(config) {
    if value.as_str() == REDACTED {
      value.clear();
    }
  }
}

/// Replaces [REDACTED] secrets in a partial config with the current
/// value (from the config with its secrets opened), so they are
/// unchanged. Cleared when there is no current value for the field
/// (eg. the Alerter's endpoint type changes).
pub fn restore_redacted_partial<T: KomodoResource>(
  config: &mut T::PartialConfig,
  current_opened: &T::Config,
) {
  let secrets = T::partial_config_secrets(config);
  if !secrets.iter().any(|(_, value)| value.as_str() == REDACTED) {
    return;
  }
  let mut current = current_opened.clone();
  let current = T::config_secrets(&mut current);
  for (field, value) in secrets {
    if value.as_str() != REDACTED {
      continue;
    }
    match current.iter().find(|(f, _)| *f == field) {
      Some((_, current)) => value.clone_from(current),
      None => value.clear(),
    }
  }
}

/// The names of the secrets in a partial config (eg. an update diff)
/// which differ from the current (opened) config: the redacted tomls
/// don't show their changes.
pub fn changed_secrets<T: KomodoResource>(
  config: &mut T::PartialConfig,
  current_opened: &T::Config,
) -> Vec<&'static str> {
  let secrets = T::partial_config_secrets(config);
  if secrets.is_empty() {
    return Vec::new();
  }
  let mut current = current_opened.clone();
  let current = T::config_secrets(&mut current);
  secrets
    .into_iter()
    .filter(|(field, value)| {
      current
        .iter()
        .find(|(f, _)| f == field)
        .map(|(_, current)| current.as_str() != value.as_str())
        .unwrap_or(!value.is_empty())
    })
    .map(|(field, _)| secret_name(field))
    .collect()
}

/// The field path within the config, eg. `endpoint.params.url`.
pub fn secret_name(field: FieldId) -> &'static str {
  field.path.strip_prefix("config.").unwrap_or(field.path)
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::{
    alerter::{
      Alerter, AlerterConfig, AlerterEndpoint, CustomAlerterEndpoint,
      DiscordAlerterEndpoint, NtfyAlerterEndpoint,
      PartialAlerterConfig, PushoverAlerterEndpoint,
      SlackAlerterEndpoint,
    },
    server::{Server, ServerConfig},
  };

  use super::*;

  const ID: &str = "65f0c0ffee65f0c0ffee65f0";

  fn fields_of<T: KomodoResource>(
    mut config: T::Config,
  ) -> Vec<FieldId> {
    T::config_secrets(&mut config)
      .into_iter()
      .map(|(field, _)| field)
      .collect()
  }

  fn partial_fields_of<T: KomodoResource>(
    mut config: T::PartialConfig,
  ) -> Vec<FieldId> {
    T::partial_config_secrets(&mut config)
      .into_iter()
      .map(|(field, _)| field)
      .collect()
  }

  fn secrets_of<T: KomodoResource>(
    config: &T::Config,
  ) -> Vec<String> {
    let mut config = config.clone();
    T::config_secrets(&mut config)
      .into_iter()
      .map(|(_, value)| value.clone())
      .collect()
  }

  fn partial_secrets_of<T: KomodoResource>(
    config: &T::PartialConfig,
  ) -> Vec<String> {
    let mut config = config.clone();
    T::partial_config_secrets(&mut config)
      .into_iter()
      .map(|(_, value)| value.clone())
      .collect()
  }

  fn alerter_endpoints(url: &str) -> Vec<AlerterEndpoint> {
    let url = url.to_string();
    vec![
      AlerterEndpoint::Custom(CustomAlerterEndpoint {
        url: url.clone(),
      }),
      AlerterEndpoint::Slack(SlackAlerterEndpoint {
        url: url.clone(),
      }),
      AlerterEndpoint::Discord(DiscordAlerterEndpoint {
        url: url.clone(),
      }),
      AlerterEndpoint::Ntfy(NtfyAlerterEndpoint {
        url: url.clone(),
        email: Some(String::from("me@example.com")),
      }),
      AlerterEndpoint::Pushover(PushoverAlerterEndpoint { url }),
    ]
  }

  /// An Alerter config with the Slack endpoint `url`.
  fn slack(url: &str) -> AlerterConfig {
    AlerterConfig {
      endpoint: alerter_endpoints(url)[1].clone(),
      ..Default::default()
    }
  }

  /// Every accessor names exactly the fields the startup sweep
  /// encrypts, so values written and swept agree.
  #[test]
  fn accessor_fields_match_the_sweep_registry() {
    for endpoint in alerter_endpoints("") {
      let fields = fields_of::<Alerter>(AlerterConfig {
        endpoint,
        ..Default::default()
      });
      assert_eq!(fields, vec![encryption::ALERTER_ENDPOINT_URL]);
    }
    // The other resource types have no config secrets.
    assert!(fields_of::<Server>(ServerConfig::default()).is_empty());

    // Each resource type names its own entity.
    let types = [Alerter::resource_type(), Server::resource_type()];
    let swept = database::encryption::registry()
      .into_iter()
      .map(|field| field.field)
      .filter(|field| {
        types.iter().any(|entity| entity.as_ref() == field.entity)
      })
      .collect::<Vec<_>>();
    assert_eq!(swept, vec![encryption::ALERTER_ENDPOINT_URL]);
  }

  #[test]
  fn partial_accessors_only_yield_present_secrets() {
    assert!(
      partial_fields_of::<Alerter>(PartialAlerterConfig::default())
        .is_empty()
    );
    for endpoint in alerter_endpoints("") {
      assert_eq!(
        partial_fields_of::<Alerter>(PartialAlerterConfig {
          endpoint: Some(endpoint),
          ..Default::default()
        }),
        vec![encryption::ALERTER_ENDPOINT_URL]
      );
    }
  }

  #[test]
  fn redact_leaves_empty_secrets_empty() {
    let mut config = slack("https://hooks.example.com/hunter2");
    redact_config::<Alerter>(&mut config);
    assert_eq!(secrets_of::<Alerter>(&config), [REDACTED]);

    let mut config = slack("");
    redact_config::<Alerter>(&mut config);
    assert_eq!(secrets_of::<Alerter>(&config), [""]);

    for endpoint in alerter_endpoints("https://hooks.example.com/abc")
    {
      let mut partial = PartialAlerterConfig {
        endpoint: Some(endpoint),
        ..Default::default()
      };
      redact_partial_config::<Alerter>(&mut partial);
      assert_eq!(partial_secrets_of::<Alerter>(&partial), [REDACTED]);
      // The ntfy email is not a secret.
      if let Some(AlerterEndpoint::Ntfy(ntfy)) = &partial.endpoint {
        assert_eq!(ntfy.email.as_deref(), Some("me@example.com"));
      }
    }

    let json = redacted_partial_json::<Alerter>(
      &slack("https://hooks.example.com/hunter2").into(),
    );
    assert!(!json.contains("hunter2"), "{json}");
    assert!(json.contains(REDACTED), "{json}");
  }

  #[test]
  fn clear_redacted_only_clears_placeholders() {
    for (given, kept) in
      [(REDACTED, ""), ("https://new", "https://new")]
    {
      let mut partial: PartialAlerterConfig = slack(given).into();
      clear_redacted_partial::<Alerter>(&mut partial);
      assert_eq!(partial_secrets_of::<Alerter>(&partial), [kept]);
    }
  }

  /// The url of whichever endpoint type: the current one in place of
  /// the placeholder, a new one as given.
  #[test]
  fn restore_redacted_takes_the_current_value() {
    let current = slack("https://current");
    for (given, kept) in [
      (REDACTED, "https://current"),
      ("https://new", "https://new"),
    ] {
      let mut partial: PartialAlerterConfig = slack(given).into();
      restore_redacted_partial::<Alerter>(&mut partial, &current);
      assert_eq!(partial_secrets_of::<Alerter>(&partial), [kept]);
    }
  }

  #[test]
  fn changed_secrets_compares_against_current() {
    let current = slack("https://current");
    let mut partial: PartialAlerterConfig = current.clone().into();
    assert!(
      changed_secrets::<Alerter>(&mut partial, &current).is_empty()
    );
    let mut partial: PartialAlerterConfig =
      slack("https://new").into();
    assert_eq!(
      changed_secrets::<Alerter>(&mut partial, &current),
      ["endpoint.params.url"]
    );
    let mut partial = PartialAlerterConfig::default();
    assert!(
      changed_secrets::<Alerter>(&mut partial, &current).is_empty()
    );

    // An endpoint diff from another field (the ntfy email).
    let current = AlerterConfig {
      endpoint: alerter_endpoints("https://ntfy")[3].clone(),
      ..Default::default()
    };
    let mut partial = PartialAlerterConfig {
      endpoint: Some(AlerterEndpoint::Ntfy(NtfyAlerterEndpoint {
        url: String::from("https://ntfy"),
        email: None,
      })),
      ..Default::default()
    };
    assert!(
      changed_secrets::<Alerter>(&mut partial, &current).is_empty()
    );
  }

  #[test]
  fn seal_open_round_trip_per_resource_type() {
    encryption::init_test_keys();

    fn round_trip<T: KomodoResource>(config: T::Config) {
      let plain = secrets_of::<T>(&config);
      assert!(plain.iter().all(|value| !value.is_empty()));

      let mut sealed = config.clone();
      seal_config::<T>(ID, &mut sealed).unwrap();
      for value in secrets_of::<T>(&sealed) {
        assert!(database::encryption::is_sealed(&value), "{value}");
      }
      // Sealing again is refused rather than double encrypting, as
      // a bad request (400): the value came in a create / update.
      let e = seal_config::<T>(ID, &mut sealed.clone()).unwrap_err();
      assert_eq!(
        crate::helpers::status::marked_status(e.into()).status,
        mogh_error::StatusCode::BAD_REQUEST
      );
      let mut resent: T::PartialConfig = sealed.clone().into();
      let e = seal_partial_config::<T>(ID, &mut resent).unwrap_err();
      assert_eq!(
        crate::helpers::status::marked_status(e.into()).status,
        mogh_error::StatusCode::BAD_REQUEST
      );

      let mut opened = sealed.clone();
      open_config::<T>(ID, &mut opened);
      assert_eq!(secrets_of::<T>(&opened), plain);

      // Bound to the resource id: fails to open, left as stored.
      let other = "65f0c0ffee65f0c0ffee65f1";
      let mut kept = sealed.clone();
      open_config::<T>(other, &mut kept);
      assert_eq!(secrets_of::<T>(&kept), secrets_of::<T>(&sealed));
      let read = |id: &str| {
        let mut resource = Resource::<T::Config, T::Info> {
          id: id.to_string(),
          config: sealed.clone(),
          ..Default::default()
        };
        open_or_redact::<T>(&mut resource);
        secrets_of::<T>(&resource.config)
      };
      assert!(read(other).iter().all(|value| value == REDACTED));
      assert_eq!(read(ID), plain);

      // Partial configs seal the same way.
      let mut partial: T::PartialConfig = config.clone().into();
      seal_partial_config::<T>(ID, &mut partial).unwrap();
      let mut from_partial: T::Config = partial.into();
      for value in secrets_of::<T>(&from_partial) {
        assert!(database::encryption::is_sealed(&value), "{value}");
      }
      open_config::<T>(ID, &mut from_partial);
      assert_eq!(secrets_of::<T>(&from_partial), plain);
    }

    for endpoint in alerter_endpoints("https://hooks.example.com/x") {
      round_trip::<Alerter>(AlerterConfig {
        endpoint,
        ..Default::default()
      });
    }

    // Empty secrets stay empty.
    let mut config = slack("");
    seal_config::<Alerter>(ID, &mut config).unwrap();
    assert_eq!(secrets_of::<Alerter>(&config), [""]);

    // Legacy plaintext passes through open.
    let mut config = slack("https://legacy");
    open_config::<Alerter>(ID, &mut config);
    assert_eq!(secrets_of::<Alerter>(&config), ["https://legacy"]);
  }
}
