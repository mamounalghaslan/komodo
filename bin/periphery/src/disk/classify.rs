//! Decides what of Docker's data is unused. Nothing here asks Docker.

use std::collections::HashMap;

use komodo_client::entities::disk_scan::{
  DiskItem, DiskItemKind, ImageOrigin,
};

use crate::docker::COMPOSE_PROJECT_LABEL;

use super::usage::{RawContainer, RawUsage, bare_id, unix_ms};

/// The start of the labels GitLab Runner sets on its cache volumes.
const GITLAB_RUNNER_LABEL: &str = "com.gitlab.gitlab-runner";

/// The id of the one item which is all the build cache.
const BUILD_CACHE_ID: &str = "build-cache";

/// What decides if a container is unused, and what it uses.
#[derive(Debug, Clone, Default)]
pub struct ContainerDetail {
  pub id: String,
  pub name: String,
  pub image_id: String,
  /// As Docker writes it, eg. `running`.
  pub state: String,
  /// The names of the volumes it refers to.
  pub volumes: Vec<String>,
  /// The references of the images it mounts, eg. `alpine:3.20`.
  pub mounted_images: Vec<String>,
  pub project: Option<String>,
  /// Unix timestamp in milliseconds.
  pub created_at: Option<i64>,
  /// When it stopped, Unix timestamp in milliseconds. The container
  /// list doesn't have it.
  pub finished_at: Option<i64>,
}

impl From<RawContainer> for ContainerDetail {
  fn from(container: RawContainer) -> Self {
    let RawContainer {
      id,
      names,
      image_id,
      state,
      mut labels,
      created,
      mounts,
      ..
    } = container;
    let mounted = |kind: &str| {
      mounts
        .iter()
        .filter(|mount| mount.kind == kind && !mount.name.is_empty())
        .map(|mount| mount.name.clone())
        .collect()
    };
    ContainerDetail {
      name: names
        .first()
        .map(|name| name.trim_start_matches('/').to_string())
        .unwrap_or_else(|| id.clone()),
      volumes: mounted("volume"),
      mounted_images: mounted("image"),
      project: labels.remove(COMPOSE_PROJECT_LABEL),
      created_at: seconds_to_ms(created),
      finished_at: None,
      id,
      image_id,
      state,
    }
  }
}

/// Whether the container needs its image: it runs, is paused or
/// restarts. So does one in a state not known here.
pub fn is_in_use(container: &ContainerDetail) -> bool {
  !matches!(container.state.as_str(), "exited" | "dead" | "created")
}

/// The containers which use an image, in any state. The image is
/// unused when none of them [is_in_use].
pub fn image_users<'a>(
  id: &'a str,
  tags: &'a [String],
  containers: &'a [ContainerDetail],
) -> impl Iterator<Item = &'a ContainerDetail> {
  containers.iter().filter(move |container| {
    // By id, as the container may have been started from another tag.
    bare_id(&container.image_id) == bare_id(id)
      || container.mounted_images.iter().any(|mounted| {
        bare_id(mounted) == bare_id(id)
          || tags.iter().any(|tag| {
            tag == mounted
              || tag.strip_suffix(":latest") == Some(mounted)
          })
      })
  })
}

/// The containers which refer to a volume, in any state. The volume
/// is unused when there are none.
pub fn volume_users<'a>(
  name: &'a str,
  containers: &'a [ContainerDetail],
) -> impl Iterator<Item = &'a ContainerDetail> {
  containers.iter().filter(move |container| {
    container.volumes.iter().any(|volume| volume == name)
  })
}

/// GitLab Runner marks its cache volumes with labels, older versions
/// only by the name: `runner-<runner>-cache-<hash>`.
fn is_ci_cache(name: &str, labels: &HashMap<String, String>) -> bool {
  labels
    .keys()
    .any(|label| label.starts_with(GITLAB_RUNNER_LABEL))
    || name
      .strip_prefix("runner-")
      .and_then(|name| name.split_once("-cache-"))
      .is_some_and(|(runner, hash)| {
        !runner.is_empty() && !hash.is_empty()
      })
}

/// Docker writes 0 or the year 1 when it doesn't know the time.
fn seconds_to_ms(seconds: i64) -> Option<i64> {
  (seconds > 0).then(|| seconds * 1000)
}

/// All unused data in `usage`. `containers` are all containers,
/// listed after the usage was measured, and `images` the origin of
/// each image by its id in `usage`.
pub fn waste(
  usage: RawUsage,
  containers: &[ContainerDetail],
  images: &HashMap<String, ImageOrigin>,
) -> Vec<DiskItem> {
  let details = containers
    .iter()
    .map(|container| (container.id.as_str(), container))
    .collect::<HashMap<_, _>>();
  let mut items = Vec::new();

  for container in usage.containers {
    // Deleted since it was measured when there is no detail.
    let Some(detail) = details
      .get(container.id.as_str())
      .filter(|detail| !is_in_use(detail))
    else {
      continue;
    };
    items.push(DiskItem {
      name: detail.name.clone(),
      bytes: container.size_rw.max(0),
      project: detail.project.clone(),
      created_at: detail.created_at,
      last_used_at: detail.finished_at,
      ..item(DiskItemKind::Container, container.id)
    });
  }

  for mut image in usage.images {
    let users = image_users(&image.id, &image.repo_tags, containers)
      .collect::<Vec<_>>();
    if users.iter().any(|container| is_in_use(container)) {
      continue;
    }
    let blocked_by =
      users.iter().map(|container| container.id.clone()).collect();
    let last_used_at = users
      .iter()
      .filter_map(|container| container.finished_at)
      .max();
    // How Docker writes "no tag" in places.
    image.repo_tags.retain(|tag| !tag.contains("<none>"));
    items.push(DiskItem {
      name: image.repo_tags.first().cloned().unwrap_or_else(|| {
        bare_id(&image.id).chars().take(12).collect()
      }),
      bytes: (image.size - image.shared_size.max(0)).max(0),
      project: image.labels.remove(COMPOSE_PROJECT_LABEL),
      created_at: seconds_to_ms(image.created),
      last_used_at,
      blocked_by,
      origin: images.get(&image.id).copied().unwrap_or_default(),
      tags: image.repo_tags,
      ..item(DiskItemKind::Image, image.id)
    });
  }

  for mut volume in usage.volumes {
    if volume_users(&volume.name, containers).next().is_some() {
      continue;
    }
    let kind = if is_ci_cache(&volume.name, &volume.labels) {
      DiskItemKind::CiCache
    } else {
      DiskItemKind::Volume
    };
    items.push(DiskItem {
      name: volume.name.clone(),
      bytes: volume.usage_data.size.max(0),
      project: volume.labels.remove(COMPOSE_PROJECT_LABEL),
      created_at: unix_ms(&volume.created_at),
      ..item(kind, volume.name)
    });
  }

  let cache = usage
    .build_cache
    .iter()
    .filter(|entry| !entry.in_use)
    .collect::<Vec<_>>();
  if !cache.is_empty() {
    items.push(DiskItem {
      name: String::from("Docker build cache"),
      count: cache.len() as u32,
      // An image has the shared entries too: deleting them here frees
      // nothing.
      bytes: cache
        .iter()
        .filter(|entry| !entry.shared)
        .map(|entry| entry.size.max(0))
        .sum(),
      last_used_at: cache
        .iter()
        .filter_map(|entry| unix_ms(&entry.last_used_at))
        .max(),
      ..item(DiskItemKind::BuildCache, String::from(BUILD_CACHE_ID))
    });
  }
  items
}

/// An item with nothing known but what it is.
fn item(kind: DiskItemKind, id: String) -> DiskItem {
  DiskItem {
    kind,
    id,
    name: String::new(),
    tags: Vec::new(),
    count: 1,
    bytes: 0,
    project: None,
    created_at: None,
    last_used_at: None,
    blocked_by: Vec::new(),
    origin: ImageOrigin::Unknown,
    registry: None,
    deleted_at: None,
    update_id: None,
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::{super::usage::parse_usage, *};

  const APP: &str = "sha256:app";

  fn container(id: &str, state: &str) -> ContainerDetail {
    ContainerDetail {
      id: id.to_string(),
      name: id.to_string(),
      image_id: APP.to_string(),
      state: state.to_string(),
      ..Default::default()
    }
  }

  /// A Docker with one image, two volumes and the containers given.
  fn usage(containers: &[ContainerDetail]) -> RawUsage {
    let containers = containers
      .iter()
      .map(|c| json!({ "Id": c.id, "SizeRw": 7 }))
      .collect::<Vec<_>>();
    let json = json!({
      "Images": [{
        "Id": APP, "RepoTags": ["app:1", "app:latest"],
        "Size": 100, "SharedSize": 60, "Created": 1,
        "RepoDigests": ["registry.example.com/app@sha256:app"],
      }],
      "Containers": containers,
      "Volumes": [
        { "Name": "data", "UsageData": { "Size": 5 } },
        { "Name": "old", "UsageData": { "Size": -1 } },
      ],
      "BuildCache": [],
    });
    parse_usage(&serde_json::to_vec(&json).unwrap()).unwrap()
  }

  fn scan(containers: &[ContainerDetail]) -> Vec<DiskItem> {
    waste(usage(containers), containers, &HashMap::new())
  }

  fn ids(items: &[DiskItem], kind: DiskItemKind) -> Vec<&str> {
    items
      .iter()
      .filter(|item| item.kind == kind)
      .map(|item| item.id.as_str())
      .collect()
  }

  #[test]
  fn paused_and_restarting_containers_are_never_waste() {
    let containers = [
      "running",
      "paused",
      "restarting",
      "removing",
      "added-by-a-later-docker",
      "",
      "exited",
      "dead",
      "created",
    ]
    .map(|state| container(state, state));
    let items = scan(&containers);
    assert_eq!(
      ids(&items, DiskItemKind::Container),
      ["exited", "dead", "created"]
    );
    for used in &containers[..6] {
      let items = scan(std::slice::from_ref(used));
      assert!(ids(&items, DiskItemKind::Image).is_empty());
    }
  }

  #[test]
  fn a_container_gone_since_the_measurement_is_left_out() {
    let items = waste(
      usage(&[container("gone", "exited")]),
      &[],
      &HashMap::new(),
    );
    assert!(ids(&items, DiskItemKind::Container).is_empty());
  }

  /// Images are told apart by id: a container started from `app:1`
  /// also keeps `app:latest`.
  #[test]
  fn an_image_used_by_a_running_container_under_another_tag_is_not_waste()
   {
    let running = container("web", "running");
    assert!(ids(&scan(&[running]), DiskItemKind::Image).is_empty());
    // Podman leaves the `sha256:` out in places.
    let mut podman = container("web", "running");
    podman.image_id = "app".to_string();
    assert!(ids(&scan(&[podman]), DiskItemKind::Image).is_empty());
  }

  #[test]
  fn an_image_mounted_into_a_running_container_is_not_waste() {
    for (reference, listed) in
      [("app:1", 0), ("app", 0), ("app:2", 1), ("sha256:app", 0)]
    {
      let mut mounting = container("web", "running");
      mounting.image_id = "sha256:other".to_string();
      mounting.mounted_images = vec![reference.to_string()];
      let items = scan(&[mounting]);
      assert_eq!(
        ids(&items, DiskItemKind::Image).len(),
        listed,
        "{reference}"
      );
    }
  }

  #[test]
  fn an_image_used_by_stopped_containers_names_them() {
    let mut first = container("first", "exited");
    first.finished_at = Some(1000);
    let mut second = container("second", "exited");
    second.finished_at = Some(3000);
    let mut other = container("other", "exited");
    other.image_id = "sha256:other".to_string();
    let items =
      scan(&[first, second, container("never", "created"), other]);
    let image = items
      .iter()
      .find(|item| item.kind == DiskItemKind::Image)
      .unwrap();
    assert_eq!(image.blocked_by, ["first", "second", "never"]);
    assert_eq!(image.last_used_at, Some(3000));
    assert_eq!(image.tags, ["app:1", "app:latest"]);
    // Without such a container, its last use is unknown.
    let items = scan(&[]);
    assert!(items[0].blocked_by.is_empty());
    assert_eq!(items[0].last_used_at, None);
  }

  #[test]
  fn a_volume_of_a_stopped_container_is_not_waste() {
    for state in ["exited", "created", "running"] {
      let mut container = container("db", state);
      container.volumes = vec!["data".to_string()];
      let items = scan(&[container]);
      assert_eq!(ids(&items, DiskItemKind::Volume), ["old"]);
    }
    let items = scan(&[]);
    assert_eq!(ids(&items, DiskItemKind::Volume), ["data", "old"]);
    // Docker couldn't measure "old".
    assert_eq!(items.last().unwrap().bytes, 0);
  }

  #[test]
  fn gitlab_runner_cache_volumes_are_ci_cache() {
    let volume = |name: &str, label: &str| {
      let json = json!({
        "Images": [], "Containers": [], "BuildCache": [],
        "Volumes": [{ "Name": name, "Labels": { label: "x" } }],
      });
      let usage =
        parse_usage(&serde_json::to_vec(&json).unwrap()).unwrap();
      waste(usage, &[], &HashMap::new())[0].kind
    };
    for (name, label) in [
      ("a", "com.gitlab.gitlab-runner.type"),
      ("a", "com.gitlab.gitlab-runner.job.id"),
      ("runner-x1-project-3-concurrent-0-cache-3c3f0", "team"),
      ("runner-x-cache-y", "team"),
    ] {
      assert_eq!(
        volume(name, label),
        DiskItemKind::CiCache,
        "{name} {label}"
      );
    }
    for name in [
      "data",
      "runner-config",
      "runner-cache-y",
      "runner-x-cache-",
      "my-runner-x-cache-y",
    ] {
      assert_eq!(
        volume(name, "team"),
        DiskItemKind::Volume,
        "{name}"
      );
    }
  }

  #[test]
  fn build_cache_in_use_is_left_out() {
    let cache = |entries: serde_json::Value| {
      let json = json!({
        "Images": [], "Containers": [], "Volumes": [],
        "BuildCache": entries,
      });
      let usage =
        parse_usage(&serde_json::to_vec(&json).unwrap()).unwrap();
      waste(usage, &[], &HashMap::new())
    };
    let used = json!({ "InUse": true, "Size": 1000,
      "LastUsedAt": "2026-12-23T09:00:00Z" });
    let items = cache(json!([
      used,
      { "Size": 10, "LastUsedAt": "2026-12-23T08:00:00Z" },
      { "Size": 20, "LastUsedAt": "2026-12-22T08:00:00Z" },
      // An image has it too: deleting it frees nothing.
      { "Size": 500, "Shared": true, "LastUsedAt": null },
    ]));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "build-cache");
    assert_eq!(items[0].count, 3);
    assert_eq!(items[0].bytes, 30);
    assert_eq!(items[0].last_used_at, Some(1798012800000));
    assert_eq!(cache(json!([used])), []);
  }

  #[test]
  fn shared_layers_are_not_counted() {
    let bytes = |shared: i64| {
      let mut usage = usage(&[]);
      usage.images[0].shared_size = shared;
      waste(usage, &[], &HashMap::new())[0].bytes
    };
    assert_eq!(bytes(60), 40);
    assert_eq!(bytes(0), 100);
    // Not measured.
    assert_eq!(bytes(-1), 100);
  }

  /// A digest of a registry says nothing: images built on the server
  /// have one too.
  #[test]
  fn origin_is_only_what_docker_says() {
    let origin = |images: &[(String, ImageOrigin)]| {
      let images = images.iter().cloned().collect();
      waste(usage(&[]), &[], &images)[0].origin
    };
    let app = || APP.to_string();
    assert_eq!(origin(&[]), ImageOrigin::Unknown);
    assert_eq!(
      origin(&[("other".into(), ImageOrigin::Pulled)]),
      ImageOrigin::Unknown
    );
    assert_eq!(
      origin(&[(app(), ImageOrigin::Pulled)]),
      ImageOrigin::Pulled
    );
    assert_eq!(
      origin(&[(app(), ImageOrigin::Built)]),
      ImageOrigin::Built
    );
  }

  #[test]
  fn an_untagged_image_is_named_by_its_id() {
    let mut usage = usage(&[]);
    usage.images[0].id =
      format!("sha256:{}", "0123456789abcdef".repeat(4));
    usage.images[0].repo_tags = vec!["<none>:<none>".to_string()];
    let items = waste(usage, &[], &HashMap::new());
    assert_eq!(items[0].name, "0123456789ab");
    assert!(items[0].tags.is_empty());
  }
}
