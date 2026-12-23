//! Reads Docker's disk usage, in both formats it answers in.

use std::collections::HashMap;

use anyhow::{Context, anyhow};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Map, Value};

use super::DockerApi;

/// All images, containers, volumes and build cache Docker has, used
/// or not, with their sizes.
#[derive(Debug, Default)]
pub struct RawUsage {
  pub images: Vec<RawImage>,
  pub containers: Vec<RawContainer>,
  pub volumes: Vec<RawVolume>,
  pub build_cache: Vec<RawBuildCache>,
}

/// An image, of the disk usage or the image list.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawImage {
  pub id: String,
  #[serde(default, deserialize_with = "null_as_default")]
  pub repo_tags: Vec<String>,
  /// None when they are left out. That isn't "none", which Docker 24
  /// writes as `null`.
  #[serde(default, deserialize_with = "null_as_none_of_them")]
  pub repo_digests: Option<Vec<String>>,
  #[serde(default, deserialize_with = "null_as_default")]
  pub labels: HashMap<String, String>,
  /// Unix timestamp in seconds.
  #[serde(default)]
  pub created: i64,
  #[serde(default)]
  pub size: i64,
  /// The part of the size in layers other images have too. -1 when
  /// Docker didn't measure it.
  #[serde(default = "not_measured")]
  pub shared_size: i64,
}

/// A container, of the disk usage or the container list.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawContainer {
  pub id: String,
  #[serde(default, deserialize_with = "null_as_default")]
  pub names: Vec<String>,
  /// Empty when it isn't known, see [known_image_id].
  #[serde(
    default,
    rename = "ImageID",
    deserialize_with = "known_image_id"
  )]
  pub image_id: String,
  #[serde(default)]
  pub state: String,
  #[serde(default, deserialize_with = "null_as_default")]
  pub labels: HashMap<String, String>,
  /// Unix timestamp in seconds.
  #[serde(default)]
  pub created: i64,
  /// What the container wrote. Left out when it is 0.
  #[serde(default)]
  pub size_rw: i64,
  /// None when Docker leaves them out. That doesn't mean there are
  /// none: Podman 3 always writes `null` here.
  #[serde(default)]
  pub mounts: Option<Vec<RawMount>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawMount {
  #[serde(default, rename = "Type")]
  pub kind: String,
  /// The volume's name, or the reference of a mounted image.
  #[serde(default)]
  pub name: String,
  /// Where the data is on the disk. Podman has the reference of a
  /// mounted image here.
  #[serde(default)]
  pub source: String,
}

impl RawMount {
  /// The reference of the image, if this mounts one.
  pub fn image(&self) -> Option<&str> {
    (self.kind == "image").then_some(if self.name.is_empty() {
      &self.source
    } else {
      &self.name
    })
  }

  /// Whether it tells all that is needed: its kind, and which volume
  /// or image it is.
  pub fn is_known(&self) -> bool {
    match self.kind.as_str() {
      "" => false,
      "volume" => !self.name.is_empty(),
      "image" => self.image().is_some_and(|image| !image.is_empty()),
      _ => true,
    }
  }
}

/// A volume, of the disk usage or the volume list.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawVolume {
  pub name: String,
  #[serde(default, deserialize_with = "null_as_default")]
  pub labels: HashMap<String, String>,
  #[serde(default, deserialize_with = "null_as_default")]
  pub created_at: String,
  #[serde(default, deserialize_with = "null_as_default")]
  pub usage_data: RawVolumeUsage,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawVolumeUsage {
  /// -1 when Docker can't measure the volume.
  #[serde(default)]
  pub size: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawBuildCache {
  #[serde(default)]
  pub in_use: bool,
  /// An image has the same data, so deleting this frees nothing.
  #[serde(default)]
  pub shared: bool,
  #[serde(default)]
  pub size: i64,
  #[serde(default, deserialize_with = "null_as_default")]
  pub last_used_at: String,
}

/// Docker writes an empty list or map as `null` in places.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
  D: Deserializer<'de>,
  T: Default + Deserialize<'de>,
{
  Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// [null_as_default] of a list which may also be left out.
fn null_as_none_of_them<'de, D>(
  deserializer: D,
) -> Result<Option<Vec<String>>, D::Error>
where
  D: Deserializer<'de>,
{
  null_as_default(deserializer).map(Some)
}

/// The id of a container's image, empty when the container has none.
/// Podman writes `sha256:` without an id then, or nothing.
pub fn known_image_id<'de, D>(
  deserializer: D,
) -> Result<String, D::Error>
where
  D: Deserializer<'de>,
{
  let id: String = null_as_default(deserializer)?;
  Ok(if bare_id(&id).is_empty() {
    String::new()
  } else {
    id
  })
}

fn not_measured() -> i64 {
  -1
}

/// Asks the Docker at `host` for all it has and how big it is.
pub async fn disk_usage(host: &str) -> anyhow::Result<RawUsage> {
  #[derive(Deserialize)]
  #[serde(rename_all = "PascalCase")]
  struct Volumes {
    #[serde(default, deserialize_with = "null_as_default")]
    volumes: Vec<RawVolume>,
  }
  let api = DockerApi::connect(host)?;
  // `verbose` asks a new Docker for the objects and not only their
  // totals. Older ones ignore it.
  let mut usage =
    parse_usage(&api.get_bytes("/system/df?verbose=1").await?)?;
  let (images, volumes) = tokio::try_join!(
    api.get("/images/json"),
    api.get::<Volumes>("/volumes"),
  )?;
  usage.fill_in(images, volumes.volumes);
  Ok(usage)
}

/// Reads the answer of `GET /system/df`.
pub fn parse_usage(json: &[u8]) -> anyhow::Result<RawUsage> {
  let mut answer: Map<String, Value> =
    serde_json::from_slice(json)
      .context("Failed to read Docker's disk usage")?;
  let mut images: Vec<RawImage> = Vec::new();
  // Podman lists an image once per tag.
  for image in objects(&mut answer, "ImageUsage", "Images")? {
    let image: RawImage = image;
    match images.iter_mut().find(|known| known.id == image.id) {
      Some(known) => known.repo_tags.extend(image.repo_tags),
      None => images.push(image),
    }
  }
  Ok(RawUsage {
    images,
    containers: objects(&mut answer, "ContainerUsage", "Containers")?,
    volumes: objects(&mut answer, "VolumeUsage", "Volumes")?,
    build_cache: objects(
      &mut answer,
      "BuildCacheUsage",
      "BuildCache",
    )?,
  })
}

/// Reads the build cache of an answer of `GET /system/df`, which may
/// leave out the rest.
pub fn parse_build_cache(
  json: &[u8],
) -> anyhow::Result<Vec<RawBuildCache>> {
  let mut answer: Map<String, Value> =
    serde_json::from_slice(json)
      .context("Failed to read Docker's disk usage")?;
  objects(&mut answer, "BuildCacheUsage", "BuildCache")
}

/// The objects of one kind: `new` holds them in the format of API
/// 1.52 and later, `old` in the one before. An answer with neither is
/// an error, as "nothing found" would be wrong.
fn objects<T: DeserializeOwned>(
  answer: &mut Map<String, Value>,
  new: &str,
  old: &str,
) -> anyhow::Result<Vec<T>> {
  #[derive(Deserialize)]
  #[serde(rename_all = "PascalCase", bound = "T: DeserializeOwned")]
  struct Usage<T> {
    items: Option<Vec<T>>,
    #[serde(default)]
    total_count: i64,
  }
  let unreadable = |key: &str| {
    format!("Failed to read '{key}' of Docker's disk usage")
  };
  if let Some(usage) =
    answer.remove(new).filter(|usage| !usage.is_null())
  {
    let usage: Usage<T> = serde_json::from_value(usage)
      .with_context(|| unreadable(new))?;
    // A Docker without any leaves out both.
    return match usage.items {
      Some(items) => Ok(items),
      None if usage.total_count == 0 => Ok(Vec::new()),
      None => Err(anyhow!(
        "Docker's disk usage counts {} objects in '{new}' but doesn't list them",
        usage.total_count
      )),
    };
  }
  let objects = answer.remove(old).with_context(|| {
    format!("Docker's disk usage has neither '{new}' nor '{old}'")
  })?;
  let objects: Option<Vec<T>> = serde_json::from_value(objects)
    .with_context(|| unreadable(old))?;
  Ok(objects.unwrap_or_default())
}

impl RawUsage {
  /// Podman's disk usage leaves out the labels, the creation time of
  /// volumes and all of a tag but its last part. Its lists have them.
  fn fill_in(
    &mut self,
    images: Vec<RawImage>,
    volumes: Vec<RawVolume>,
  ) {
    let mut images = images
      .into_iter()
      .map(|image| (bare_id(&image.id).to_string(), image))
      .collect::<HashMap<_, _>>();
    for image in &mut self.images {
      if let Some(listed) = images.remove(bare_id(&image.id)) {
        image.repo_tags = listed.repo_tags;
        image.repo_digests = listed.repo_digests;
        image.labels = listed.labels;
        image.created = listed.created;
      }
    }
    let mut volumes = volumes
      .into_iter()
      .map(|volume| (volume.name.clone(), volume))
      .collect::<HashMap<_, _>>();
    for volume in &mut self.volumes {
      if let Some(listed) = volumes.remove(&volume.name) {
        volume.labels = listed.labels;
        volume.created_at = listed.created_at;
      }
    }
  }
}

/// Docker's id of an object without the `sha256:`, which Podman puts
/// in front of it in some answers only.
pub fn bare_id(id: &str) -> &str {
  id.strip_prefix("sha256:").unwrap_or(id)
}

/// A time as Docker writes it in Unix milliseconds. Docker writes the
/// year 1 for "never".
pub fn unix_ms(time: &str) -> Option<i64> {
  let time: jiff::Timestamp = time.parse().ok()?;
  Some(time.as_millisecond()).filter(|ms| *ms > 0)
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::disk_scan::{DiskItem, DiskItemKind};
  use serde_json::json;

  use super::{
    super::classify::{ContainerDetail, waste},
    *,
  };

  const OLD: &[u8] =
    include_bytes!("../../tests/fixtures/df-1.43.json");
  const NEW: &[u8] =
    include_bytes!("../../tests/fixtures/df-1.52.json");
  const PODMAN: &[u8] =
    include_bytes!("../../tests/fixtures/df-podman.json");

  fn items(json: &[u8]) -> Vec<DiskItem> {
    let usage = parse_usage(json).unwrap();
    let containers = usage
      .containers
      .iter()
      .cloned()
      .map(|container| {
        let mounts = container.mounts.clone().unwrap_or_default();
        ContainerDetail::new(container, &mounts, Vec::new())
      })
      .collect::<Vec<_>>();
    let mut items = waste(usage, &containers, &HashMap::new());
    items.sort_by(|a, b| {
      (a.kind as u8, &a.name).cmp(&(b.kind as u8, &b.name))
    });
    items
  }

  /// The old format's answer with the content of a new one.
  fn in_the_old_format(new: &[u8]) -> Vec<u8> {
    let new: Value = serde_json::from_slice(new).unwrap();
    serde_json::to_vec(&json!({
      "LayersSize": new["ImageUsage"]["TotalSize"],
      "Images": new["ImageUsage"]["Items"],
      "Containers": new["ContainerUsage"]["Items"],
      "Volumes": new["VolumeUsage"]["Items"],
      "BuildCache": new["BuildCacheUsage"]["Items"],
    }))
    .unwrap()
  }

  #[test]
  fn both_answer_formats_give_the_same_items() {
    use DiskItemKind::*;
    // The same answer in either format.
    assert_eq!(items(NEW), items(&in_the_old_format(NEW)));

    // The recorded answers of an old and a new Docker holding the
    // same objects. Their sizes differ, as they store them
    // differently.
    let names = |json: &[u8]| {
      items(json)
        .into_iter()
        .map(|item| (item.kind, item.name, item.tags, item.count))
        .collect::<Vec<_>>()
    };
    let one = |kind, name: &str, tags: &[&str]| {
      let tags = tags.iter().map(|tag| tag.to_string()).collect();
      (kind, name.to_string(), tags, 1)
    };
    let mut expected = vec![
      one(Container, "km7-created", &[]),
      one(Container, "km7-stopped", &[]),
      one(Image, "alpine:3.20", &["alpine:3.20"]),
      one(Image, "km7-built:1", &["km7-built:1", "km7-built:2"]),
      one(Image, "km7-unused:1", &["km7-unused:1"]),
      one(Volume, "km7-loose", &[]),
      one(Volume, "km7-loose2", &[]),
      one(BuildCache, "Docker build cache", &[]),
      one(CiCache, "km7-labelled", &[]),
      one(
        CiCache,
        "runner-abc123-project-7-concurrent-0-cache-3c3f060a0374fc8bc39395164f415a70",
        &[],
      ),
    ];
    expected[7].3 = 8;
    assert_eq!(names(NEW), expected);
    assert_eq!(names(OLD), expected);

    let bytes = |json: &[u8]| {
      items(json)
        .iter()
        .map(|item| item.bytes)
        .collect::<Vec<_>>()
    };
    assert_eq!(
      bytes(OLD),
      [0, 400000, 0, 5000000, 900000, 1500000, 0, 147, 700000, 0]
    );
    assert_eq!(
      bytes(NEW),
      [
        8192, 413696, 81462, 10027505, 1813357, 1500000, 0, 24576,
        700000, 0
      ]
    );
  }

  #[test]
  fn an_answer_with_neither_format_is_an_error() {
    for json in [
      "{}",
      r#"{"LayersSize":0}"#,
      // One kind of object is missing.
      r#"{"Images":[],"Containers":[],"BuildCache":[]}"#,
      r#"{"ImageUsage":{},"ContainerUsage":{},"BuildCacheUsage":{}}"#,
      // Docker counts objects which it doesn't list.
      r#"{"ImageUsage":{"TotalCount":2},"ContainerUsage":{},
          "VolumeUsage":{},"BuildCacheUsage":{}}"#,
      "[]",
      "",
    ] {
      assert!(parse_usage(json.as_bytes()).is_err(), "{json}");
    }
  }

  /// The answers of daemons which hold nothing.
  #[test]
  fn an_empty_docker_has_no_items() {
    for json in [
      // Docker 24, API 1.43
      r#"{"LayersSize":0,"Images":[],"Containers":[],"Volumes":[],"BuildCache":[]}"#,
      // Docker 29, verbose
      r#"{"ImageUsage":{},"ContainerUsage":{},"VolumeUsage":{},"BuildCacheUsage":{}}"#,
      // Docker 29, API 1.52, which answers in both
      r#"{"Images":[],"Containers":[],"Volumes":[],"BuildCache":[],"ImageUsage":{},"ContainerUsage":{},"VolumeUsage":{},"BuildCacheUsage":{}}"#,
      // Empty lists as null
      r#"{"LayersSize":0,"Images":null,"Containers":null,"Volumes":null,"BuildCache":null}"#,
    ] {
      assert_eq!(items(json.as_bytes()), [], "{json}");
    }
  }

  #[test]
  fn podman_lists_an_image_once_per_tag_and_it_is_one_item() {
    let mut usage = parse_usage(PODMAN).unwrap();
    assert_eq!(usage.images.len(), 1);
    assert_eq!(usage.images[0].repo_tags, ["1", "2"]);
    assert_eq!(usage.volumes.len(), 2);

    let image = |id: &str| {
      serde_json::from_value(json!({
        "Id": id,
        "RepoTags": ["localhost/app:1", "localhost/app:2"],
        "RepoDigests": ["localhost/app@sha256:1dc8"],
        "Labels": { "com.docker.compose.project": "app" },
        "Created": 1798012822,
      }))
      .unwrap()
    };
    let volume = serde_json::from_value(json!({
      "Name": "app-attached",
      "Labels": { "team": "a" },
      "CreatedAt": "2026-12-23T08:00:23+03:00",
    }))
    .unwrap();
    let id = format!("sha256:{}", usage.images[0].id);
    usage.fill_in(vec![image("other"), image(&id)], vec![volume]);
    assert_eq!(
      usage.images[0].repo_tags,
      ["localhost/app:1", "localhost/app:2"]
    );
    assert_eq!(
      usage.images[0].repo_digests,
      Some(vec![String::from("localhost/app@sha256:1dc8")])
    );
    assert_eq!(
      usage.images[0].labels["com.docker.compose.project"],
      "app"
    );
    // The sizes stay those of the disk usage.
    assert_eq!(usage.images[0].shared_size, 7500000);
    assert_eq!(usage.volumes[0].labels["team"], "a");
    assert_eq!(usage.volumes[0].usage_data.size, 1200000);
    assert_eq!(
      unix_ms(&usage.volumes[0].created_at),
      Some(1798002023000)
    );
    // Not in the list (anymore): kept as it is.
    assert_eq!(usage.volumes[1].name, "runner-abc-cache-def");
  }

  /// Left out isn't "none", which Docker 24 writes as `null`.
  #[test]
  fn digests_left_out_are_not_known() {
    let digests = |image: Value| {
      serde_json::from_value::<RawImage>(image)
        .unwrap()
        .repo_digests
    };
    assert_eq!(digests(json!({ "Id": "a" })), None);
    for none in [json!(null), json!([])] {
      assert_eq!(
        digests(json!({ "Id": "a", "RepoDigests": none })),
        Some(Vec::new())
      );
    }
  }

  #[test]
  fn never_is_no_time() {
    assert_eq!(unix_ms("0001-01-01T00:00:00Z"), None);
    assert_eq!(unix_ms(""), None);
    assert_eq!(
      unix_ms("2026-12-23T08:00:23.951627346Z"),
      Some(1798012823951)
    );
  }

  #[tokio::test]
  async fn a_stopped_docker_is_an_error_not_zero() {
    // A port which was free a moment ago: nothing listens on it.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
      .unwrap()
      .local_addr()
      .unwrap()
      .port();
    for host in [
      format!("tcp://127.0.0.1:{port}"),
      String::from("unix:///nowhere/docker.sock"),
    ] {
      let error = disk_usage(&host).await.unwrap_err();
      assert!(format!("{error:#}").contains(&host), "{error:#}");
    }
  }

  #[tokio::test]
  async fn an_unsupported_docker_host_is_named() {
    let error = disk_usage("ssh://root@gpu-1").await.unwrap_err();
    assert!(format!("{error:#}").contains("ssh://"), "{error:#}");
  }
}
