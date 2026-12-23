//! Decides what of Docker's data is unused. Nothing here asks Docker.

use std::collections::HashMap;

use komodo_client::entities::{
  disk_scan::{DiskItem, DiskItemKind, ImageOrigin},
  komodo_timestamp,
};

use crate::docker::COMPOSE_PROJECT_LABEL;

use super::usage::{
  RawContainer, RawImage, RawMount, RawUsage, bare_id, unix_ms,
};

/// The start of the labels GitLab Runner sets on its cache volumes.
const GITLAB_RUNNER_LABEL: &str = "com.gitlab.gitlab-runner";

/// The id of the one item which is all the build cache.
pub const BUILD_CACHE_ID: &str = "build-cache";

/// How long after its creation a container may still be started by
/// what created it.
const START_LIMIT_MS: i64 = 60 * 60 * 1000;

/// What decides if a container is unused, and what it uses.
#[derive(Debug, Clone, Default)]
pub struct ContainerDetail {
  pub id: String,
  pub name: String,
  /// Empty when Docker doesn't tell, eg. for a container of Podman
  /// which has none.
  pub image_id: String,
  /// As Docker writes it, eg. `running`.
  pub state: String,
  /// The names of the volumes it refers to.
  pub volumes: Vec<String>,
  pub mounted_images: Vec<MountedImage>,
  pub project: Option<String>,
  /// Unix timestamp in milliseconds.
  pub created_at: Option<i64>,
  /// When it stopped, Unix timestamp in milliseconds. The container
  /// list doesn't have it.
  pub finished_at: Option<i64>,
}

/// An image which a container has mounted as a folder. Docker only
/// keeps the text it was mounted by.
#[derive(Debug, Clone, Default)]
pub struct MountedImage {
  /// The image which the text means now. None when it means none
  /// anymore.
  pub id: Option<String>,
  /// Whether that is surely the mounted one. A tag may have moved to
  /// another image since.
  pub certain: bool,
}

impl ContainerDetail {
  /// `mounts` are all its mounts, and `mounted_images` the images
  /// among them.
  pub fn new(
    container: RawContainer,
    mounts: &[RawMount],
    mounted_images: Vec<MountedImage>,
  ) -> Self {
    let RawContainer {
      id,
      names,
      image_id,
      state,
      mut labels,
      created,
      ..
    } = container;
    ContainerDetail {
      name: names
        .first()
        .map(|name| name.trim_start_matches('/').to_string())
        .unwrap_or_else(|| id.clone()),
      // Any name but an image's: Docker has more than one kind of
      // volume.
      volumes: mounts
        .iter()
        .filter(|mount| {
          mount.image().is_none() && !mount.name.is_empty()
        })
        .map(|mount| mount.name.clone())
        .collect(),
      mounted_images,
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
/// restarts, or may be about to start. So does one in a state not
/// known here.
pub fn is_in_use(container: &ContainerDetail) -> bool {
  !is_stopped(&container.state) || may_start_soon(container)
}

/// Whether it was created only just now, or nobody knows when, and
/// never started. Compose creates all containers first, and starts
/// each when those it depends on are healthy.
pub fn may_start_soon(container: &ContainerDetail) -> bool {
  container.state == "created"
    && container.created_at.is_none_or(|created_at| {
      komodo_timestamp() - created_at < START_LIMIT_MS
    })
}

/// Whether a container in this state neither runs nor will continue
/// by itself.
pub fn is_stopped(state: &str) -> bool {
  matches!(state, "exited" | "dead" | "created")
}

/// Whether Docker doesn't tell which image the container was created
/// from. It could be any.
fn has_unknown_image(container: &ContainerDetail) -> bool {
  container.image_id.is_empty()
}

/// Whether the container needs a mounted image, but maybe not the one
/// its text means now.
fn has_unsure_mount(container: &ContainerDetail) -> bool {
  is_in_use(container)
    && container
      .mounted_images
      .iter()
      .any(|mounted| !mounted.certain)
}

/// Whether a scan must leave out the image. Unlike for a cleanup,
/// stopped containers don't count: they can be deleted with it.
pub fn is_image_in_use(
  id: &str,
  tags: &[String],
  containers: &[ContainerDetail],
) -> bool {
  image_users(id, tags, containers).any(|container| {
    is_in_use(container) || has_unknown_image(container)
  })
}

/// Tells the admin which images are left out only because a container
/// may use them, and because of which containers.
pub fn image_notes(
  images: &[RawImage],
  containers: &[ContainerDetail],
) -> Vec<String> {
  // Those which a container surely uses are left out anyway.
  let doubtful = images
    .iter()
    .filter(|image| {
      !containers.iter().any(|container| {
        is_in_use(container)
          && (is_created_from(container, &image.id)
            || (has_mounted(container, &image.id)
              && !has_unsure_mount(container)))
      })
    })
    .collect::<Vec<_>>();
  if doubtful.is_empty() {
    return Vec::new();
  }
  let note = |what: &str,
              why: &str,
              because_of: fn(&ContainerDetail) -> bool| {
    let names = containers
      .iter()
      .filter(|container| because_of(container))
      .map(|container| container.name.as_str())
      .collect::<Vec<_>>();
    (!names.is_empty()).then(|| {
      format!(
        "{what} are left out, because {why}: {}",
        names.join(", ")
      )
    })
  };
  let notes = [
    note(
      "Images",
      "Docker doesn't tell which image these containers use",
      has_unknown_image,
    ),
    note(
      "Images",
      "these containers have an image mounted by a name which may mean another one by now",
      has_unsure_mount,
    ),
  ]
  .into_iter()
  .flatten()
  .collect::<Vec<_>>();
  // These say it of all images.
  if !notes.is_empty()
    || !doubtful.iter().any(|image| is_untagged(&image.repo_tags))
  {
    return notes;
  }
  note(
    "Untagged images",
    "these containers have an image mounted, which may be one of them",
    |container| {
      is_in_use(container) && !container.mounted_images.is_empty()
    },
  )
  .into_iter()
  .collect()
}

/// Whether none of `tags` is one: a digest or `<none>` isn't.
fn is_untagged(tags: &[String]) -> bool {
  !tags.iter().any(|tag| !tag.contains(['@', '<']))
}

/// By id, as the container may have been started from another tag.
fn is_created_from(container: &ContainerDetail, id: &str) -> bool {
  bare_id(&container.image_id) == bare_id(id)
}

/// Whether what the container has mounted means the image now.
fn has_mounted(container: &ContainerDetail, id: &str) -> bool {
  container.mounted_images.iter().any(|mounted| {
    mounted.id.as_deref().map(bare_id) == Some(bare_id(id))
  })
}

/// The containers which use an image, in any state.
///
/// One which may use any image counts as a user of each. Of an untagged
/// image, so does one in use with any image mounted: that is what a
/// moved tag leaves behind, and Docker deletes it even while it is
/// mounted.
pub fn image_users<'a>(
  id: &'a str,
  tags: &'a [String],
  containers: &'a [ContainerDetail],
) -> impl Iterator<Item = &'a ContainerDetail> {
  let untagged = is_untagged(tags);
  containers.iter().filter(move |container| {
    is_created_from(container, id)
      || has_mounted(container, id)
      || has_unknown_image(container)
      || has_unsure_mount(container)
      || (untagged
        && is_in_use(container)
        && !container.mounted_images.is_empty())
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
pub fn seconds_to_ms(seconds: i64) -> Option<i64> {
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
    if is_image_in_use(&image.id, &image.repo_tags, containers) {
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
      digests: image.repo_digests,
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
    digests: None,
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
      created_at: Some(1000),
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

  /// Compose creates all containers first, and starts one when those
  /// it depends on are healthy.
  #[test]
  fn a_container_created_just_now_is_not_waste() {
    let found = |state: &str, created_at: Option<i64>| {
      let mut container = container("web", state);
      container.created_at = created_at;
      let items = scan(&[container]);
      (
        ids(&items, DiskItemKind::Container).len(),
        ids(&items, DiskItemKind::Image).len(),
      )
    };
    let ago =
      |minutes: i64| Some(komodo_timestamp() - minutes * 60 * 1000);
    // Nor is its image. The clock may have been set back.
    for created_at in [ago(0), ago(59), ago(-5), None] {
      assert_eq!(found("created", created_at), (0, 0));
    }
    assert_eq!(found("created", ago(61)), (1, 1));
    assert_eq!(found("exited", ago(0)), (1, 1));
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
  fn an_image_which_may_be_mounted_is_not_waste() {
    let listed = |state: &str,
                  id: Option<&str>,
                  certain: bool,
                  tags: &[&str]| {
      let mut mounting = container("web", state);
      mounting.image_id = "sha256:other".to_string();
      mounting.mounted_images = vec![MountedImage {
        id: id.map(str::to_string),
        certain,
      }];
      let mut usage = usage(&[]);
      usage.images[0].repo_tags =
        tags.iter().map(|tag| tag.to_string()).collect();
      let items = waste(usage, &[mounting], &HashMap::new());
      ids(&items, DiskItemKind::Image).len() == 1
    };
    let tagged = &["app:1"][..];
    assert!(!listed("running", Some(APP), true, tagged));
    assert!(!listed("running", Some("app"), true, tagged));
    assert!(listed("running", Some("sha256:else"), true, tagged));
    // The mounted text means another image now, or none.
    assert!(!listed("running", Some("sha256:else"), false, tagged));
    assert!(!listed("running", None, false, tagged));
    for untagged in [&[][..], &["<none>:<none>"], &["app@sha256:app"]]
    {
      assert!(!listed(
        "running",
        Some("sha256:else"),
        true,
        untagged
      ));
    }
    // A stopped container keeps nothing, it is only named.
    assert!(listed("exited", Some(APP), true, tagged));
    assert!(listed("exited", None, false, &[]));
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
    let digest = String::from("registry.example.com/app@sha256:app");
    assert_eq!(image.digests, Some(vec![digest]));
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
