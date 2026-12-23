//! What a user is returned of a Docker inspect: the answers hold the
//! environment, command line and labels of what runs, and with them
//! secrets.

use anyhow::Context as _;
use komodo_client::entities::{server::Server, user::User};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
  helpers::mask::SecretMasker,
  resource::secrets::user_can_open_secrets,
};

/// The answer of an inspect on the Server `server_id`, as `user` is
/// returned it (K-B-7): as it is for admins and users with Write on
/// the Server, otherwise masked ([inspect_for_access]).
///
/// Every inspect of a Server (container, image and its history,
/// network, volume) follows this rule. A container holds the
/// environment as it was started, every secret in it.
pub async fn inspect_for_user<A>(
  answer: A,
  user: &User,
  server_id: &str,
) -> anyhow::Result<A>
where
  A: Serialize + DeserializeOwned,
{
  let plain =
    user_can_open_secrets::<Server>(user, server_id).await?;
  inspect_for_access(answer, plain, &mut None).await
}

/// [inspect_for_user] for a user who may (`plain`) or may not see the
/// secrets: every string of the answer, wherever it is (environment,
/// command, args, entrypoint, labels, healthcheck, mounts), masked
/// with the secrets Core knows, each as its `<NAME>` ([SecretMasker],
/// loaded on first use into `masker`). Object keys are left as they
/// are: they name the fields the answer is read back with.
async fn inspect_for_access<A>(
  answer: A,
  plain: bool,
  masker: &mut Option<SecretMasker>,
) -> anyhow::Result<A>
where
  A: Serialize + DeserializeOwned,
{
  if plain {
    return Ok(answer);
  }
  let masker = match masker {
    Some(masker) => masker,
    None => masker.insert(SecretMasker::load().await?),
  };
  if masker.is_empty() {
    return Ok(answer);
  }
  let plain = serde_json::to_value(answer)
    .context("Failed to read the inspect answer to mask it")?;
  masked_answer(plain, masker)
}

/// The answer as JSON (`plain`), every string of it masked, read
/// back into its type. When the fully masked answer reads back (the
/// usual case), that is it. Otherwise a replaced string is one the
/// type refuses there: a free text field takes any string, so it
/// always takes the masked text, while a string the type refuses is
/// one of a fixed set of keywords (eg. a container state `running`),
/// which is no secret even when a secret Variable holds the same
/// word. Those keep their original, found one replaced string at a
/// time: starting from the plain answer, each replacement is kept
/// when the answer still reads back with it, and undone only when it
/// doesn't (the others still plain then, so it is this one the type
/// refuses). So no free text string is left unmasked, and the plain
/// answer is never returned as a whole: an answer which still
/// doesn't read back is an error.
fn masked_answer<A: DeserializeOwned>(
  plain: serde_json::Value,
  masker: &SecretMasker,
) -> anyhow::Result<A> {
  let mut masked = plain.clone();
  let mut replaced = Vec::new();
  mask_strings(&mut masked, masker, &mut Vec::new(), &mut replaced);
  if let Ok(answer) = serde_json::from_value(masked) {
    return Ok(answer);
  }
  let mut answer = plain;
  for (path, masked_text) in replaced {
    let slot = value_at(&mut answer, &path);
    let original =
      std::mem::replace(slot, serde_json::Value::String(masked_text));
    if serde_json::from_value::<A>(answer.clone()).is_err() {
      *value_at(&mut answer, &path) = original;
    }
  }
  serde_json::from_value(answer)
    .context("Failed to read back the masked inspect answer")
}

/// A step into a JSON value: an object's field or an array's entry.
#[derive(Clone)]
enum JsonStep {
  Field(String),
  Entry(usize),
}

/// Masks every string in `value` (at `path` in the answer), listing
/// each string the masker changed in `replaced`, with its path and
/// its masked text: see [masked_answer].
fn mask_strings(
  value: &mut serde_json::Value,
  masker: &SecretMasker,
  path: &mut Vec<JsonStep>,
  replaced: &mut Vec<(Vec<JsonStep>, String)>,
) {
  match value {
    serde_json::Value::String(text) => {
      let masked = masker.mask(text);
      if masked != *text {
        replaced.push((path.clone(), masked.clone()));
        *text = masked;
      }
    }
    serde_json::Value::Array(items) => {
      for (index, item) in items.iter_mut().enumerate() {
        path.push(JsonStep::Entry(index));
        mask_strings(item, masker, path, replaced);
        path.pop();
      }
    }
    serde_json::Value::Object(fields) => {
      for (field, value) in fields.iter_mut() {
        path.push(JsonStep::Field(field.clone()));
        mask_strings(value, masker, path, replaced);
        path.pop();
      }
    }
    serde_json::Value::Null
    | serde_json::Value::Bool(_)
    | serde_json::Value::Number(_) => {}
  }
}

/// The value at `path` in `value`, a path [mask_strings] listed
/// there.
fn value_at<'a>(
  mut value: &'a mut serde_json::Value,
  path: &[JsonStep],
) -> &'a mut serde_json::Value {
  for step in path {
    value = match step {
      JsonStep::Field(field) => &mut value[field.as_str()],
      JsonStep::Entry(index) => &mut value[*index],
    };
  }
  value
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::permission::{
    PermissionLevel, PermissionLevelAndSpecifics,
  };

  use super::*;

  /// The masker of the tests: one secret, loaded already (no
  /// database needed).
  fn known_masker() -> SecretMasker {
    SecretMasker::new(
      &[(String::from("DB_PASSWORD"), String::from("hunter2"))]
        .into(),
    )
  }

  /// K-B-7: the inspect of a container, by the user's permission on
  /// the Server: Write gets it as it is. Read, with or without
  /// Inspect, gets it with every known secret masked as `<NAME>`, in
  /// every string of the answer, while a value which is no known
  /// secret stays and the answer reads back whole.
  #[tokio::test]
  async fn inspects_are_masked_below_write() {
    use komodo_client::entities::docker::container::Container;

    let container: Container = serde_json::from_value(serde_json::json!({
      "Id": "c0ffee",
      "Path": "/entrypoint.sh",
      "Args": ["--password", "hunter2"],
      "State": { "Status": "running", "Running": true },
      "Mounts": [{ "Type": "bind", "Source": "/srv/hunter2", "Destination": "/data" }],
      "Config": {
        "Env": ["DB_PASSWORD=hunter2", "MODE=literal"],
        "Cmd": ["serve", "--token=hunter2"],
        "Entrypoint": ["/entrypoint.sh"],
        "Labels": { "komodo.secret": "hunter2", "komodo.other": "literal" },
        "Healthcheck": { "Test": ["CMD", "check", "hunter2"] },
      },
    }))
    .unwrap();

    check_inspect_by_access(&container, "MODE=literal").await;
  }

  /// An inspect `answer` holding the known secret (`hunter2`) and the
  /// text `kept`, as each permission on the resource is returned it:
  /// Write as it is; Inspect with Read (and Read alone) with the
  /// secret masked as `<DB_PASSWORD>`, nothing else changed, and the
  /// answer read back into its type.
  async fn check_inspect_by_access<A>(answer: &A, kept: &str)
  where
    A: Serialize
      + DeserializeOwned
      + Clone
      + PartialEq
      + std::fmt::Debug,
  {
    let plain = serde_json::to_string(answer).unwrap();
    assert!(plain.contains("hunter2"), "{plain}");
    assert!(plain.contains(kept), "{plain}");
    for (permission, masked) in [
      (PermissionLevel::Write.into(), false),
      (PermissionLevel::Read.inspect(), true),
      (PermissionLevel::Read.into(), true),
    ] {
      // As inspect_for_user decides it (user_can_open_secrets).
      let permission: PermissionLevelAndSpecifics = permission;
      let write = permission.level >= PermissionLevel::Write;
      assert_eq!(write, !masked);
      let returned = inspect_for_access(
        answer.clone(),
        write,
        &mut Some(known_masker()),
      )
      .await
      .unwrap();
      let json = serde_json::to_string(&returned).unwrap();
      if !masked {
        assert_eq!(&returned, answer);
        continue;
      }
      assert!(!json.contains("hunter2"), "{json}");
      assert!(json.contains("<DB_PASSWORD>"), "{json}");
      assert!(json.contains(kept), "{json}");
      // As values: the order of a map's entries (the labels) isn't
      // kept between two serializations.
      assert_eq!(
        serde_json::to_value(&returned).unwrap(),
        serde_json::from_str::<serde_json::Value>(
          &plain.replace("hunter2", "<DB_PASSWORD>")
        )
        .unwrap(),
        "only the secret changed"
      );
    }
  }

  /// The other inspects of a Server (image and its history, network,
  /// volume) follow the same rule: each answer type takes the mask in
  /// the texts which can hold a secret (an image's environment, a
  /// build arg in its history, a volume's or network's driver options,
  /// labels), and reads back.
  #[tokio::test]
  async fn server_inspects_are_masked_below_write() {
    use std::collections::HashMap;

    use komodo_client::entities::docker::{
      image::{Image, ImageConfig, ImageHistoryResponseItem},
      network::Network,
      volume::Volume,
    };

    fn texts(entries: &[(&str, &str)]) -> HashMap<String, String> {
      entries
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
    }
    let env = || {
      vec![
        String::from("DB_PASSWORD=hunter2"),
        String::from("MODE=literal"),
      ]
    };
    let labels =
      || texts(&[("token", "hunter2"), ("mode", "literal")]);

    let image = Image {
      id: Some(String::from("sha256:c0ffee")),
      config: Some(ImageConfig {
        env: Some(env()),
        cmd: Some(vec![String::from("serve")]),
        labels: Some(labels()),
        ..Default::default()
      }),
      ..Default::default()
    };
    check_inspect_by_access(&image, "MODE=literal").await;
    let history = vec![
      ImageHistoryResponseItem {
        id: String::from("sha256:c0ffee"),
        created_by: String::from(
          "RUN |1 TOKEN=hunter2 /bin/sh -c make install # literal",
        ),
        ..Default::default()
      },
      ImageHistoryResponseItem {
        created_by: String::from("CMD [\"serve\"]"),
        ..Default::default()
      },
    ];
    check_inspect_by_access(&history, "make install # literal").await;
    let network = Network {
      name: Some(String::from("backend")),
      driver: Some(String::from("bridge")),
      options: texts(&[("encryption.key", "hunter2")]),
      labels: labels(),
      ..Default::default()
    };
    check_inspect_by_access(&network, "literal").await;
    let volume = Volume {
      name: String::from("media"),
      driver: String::from("local"),
      mountpoint: String::from("/var/lib/docker/volumes/media/_data"),
      options: texts(&[
        ("type", "cifs"),
        ("o", "addr=nas,username=media,password=hunter2"),
      ]),
      labels: labels(),
      ..Default::default()
    };
    check_inspect_by_access(&volume, "addr=nas,username=media").await;
  }

  /// A secret Variable whose whole value is a keyword of the answer
  /// (a container state, `running`): the answer masked everywhere
  /// doesn't read back, as the state field takes only its keywords.
  /// The keyword stays there (it is no secret), every free text
  /// holding the same word is masked, the real secret beside it too,
  /// and the answer reads back.
  #[tokio::test]
  async fn keywords_a_secret_holds_stay_in_the_inspect() {
    use komodo_client::entities::docker::container::{
      Container, ContainerStateStatusEnum,
    };

    let masker = SecretMasker::new(
      &[
        (String::from("DB_PASSWORD"), String::from("hunter2")),
        (String::from("STATE_WORD"), String::from("running")),
      ]
      .into(),
    );
    let container: Container = serde_json::from_value(serde_json::json!({
      "Id": "c0ffee",
      "State": { "Status": "running", "Running": true },
      "Config": {
        "Env": ["DB_PASSWORD=hunter2", "WHEN=running", "MODE=literal"],
        "Cmd": ["serve", "--if", "running"],
      },
    }))
    .unwrap();
    // Masked everywhere, the state doesn't read back.
    let mut everywhere = serde_json::to_value(&container).unwrap();
    mask_strings(
      &mut everywhere,
      &masker,
      &mut Vec::new(),
      &mut Vec::new(),
    );
    assert!(serde_json::from_value::<Container>(everywhere).is_err());

    let returned =
      inspect_for_access(container, false, &mut Some(masker))
        .await
        .unwrap();
    assert_eq!(
      returned.state.as_ref().unwrap().status,
      ContainerStateStatusEnum::Running
    );
    let config = returned.config.as_ref().unwrap();
    assert_eq!(
      config.env,
      [
        "DB_PASSWORD=<DB_PASSWORD>",
        "WHEN=<STATE_WORD>",
        "MODE=literal"
      ]
    );
    assert_eq!(config.cmd, ["serve", "--if", "<STATE_WORD>"]);
    assert_eq!(returned.id.as_deref(), Some("c0ffee"));
  }
}
