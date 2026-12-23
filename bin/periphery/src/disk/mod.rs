//! What Docker keeps on the disk without using it.
//!
//! The Docker API is asked directly here and not with bollard: its
//! disk usage reads only the newest answer format, and takes an
//! older one for "nothing found".

use std::{
  collections::HashMap,
  net::IpAddr,
  path::{Path, PathBuf},
  time::Duration,
};

use anyhow::{Context, anyhow};
use futures_util::{StreamExt, TryStreamExt, stream};
use komodo_client::entities::{
  disk_scan::{DiskItemKind, DockerDisk, ImageOrigin},
  stats::SingleDiskUsage,
};
use periphery_client::api::disk::ScanDiskResponse;
use reqwest::{Method, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};
use tokio::sync::{Mutex, MutexGuard};

use crate::{state::stats_client, stats::BYTES_PER_GB};

pub mod classify;
pub mod clean;
pub mod usage;

use classify::{
  ContainerDetail, MountedImage, image_notes, is_image_in_use,
  is_stopped, seconds_to_ms, waste,
};
use usage::{
  RawContainer, RawMount, bare_id, disk_usage, known_image_id,
  unix_ms,
};

/// Measuring the volumes of a big disk takes minutes. This only ends
/// a scan which hangs.
const SCAN_LIMIT: Duration = Duration::from_secs(30 * 60);
/// Where Docker listens when nothing else is configured.
const DEFAULT_DOCKER_HOST: &str = "unix:///var/run/docker.sock";
/// How many objects are inspected at the same time.
const INSPECTIONS: usize = 8;
/// How often the containers are listed before giving up on a list
/// whose containers can all be inspected.
const LISTINGS: usize = 5;

/// The address of the Docker which the agent monitors.
fn docker_host() -> anyhow::Result<String> {
  bollard::context::resolve_host(DEFAULT_DOCKER_HOST)
    .context("Failed to find the address of Docker")
}

/// Held by the scan or cleanup which runs. Core lets the server go
/// when it loses the connection, while the work goes on here.
static RUNNING: Mutex<()> = Mutex::const_new(());

/// Refuses while another one runs. The guard ends with the work, also
/// when that panics.
fn run_alone(
  running: &Mutex<()>,
) -> anyhow::Result<MutexGuard<'_, ()>> {
  running.try_lock().map_err(|_| {
    anyhow!(
      "A disk scan or cleanup is already running on this server. Try again when it is done"
    )
  })
}

/// Scans the Docker which the agent monitors.
pub async fn scan() -> anyhow::Result<ScanDiskResponse> {
  let _alone = run_alone(&RUNNING)?;
  let host = docker_host()?;
  tokio::time::timeout(SCAN_LIMIT, scan_host(&host))
    .await
    .context("Docker didn't finish measuring its disk usage within 30 minutes")?
}

async fn scan_host(host: &str) -> anyhow::Result<ScanDiskResponse> {
  let usage = disk_usage(host).await?;
  let api = DockerApi::connect(host)?;
  // Listed after the measurement, which can take minutes: a container
  // started meanwhile counts.
  let containers = api.containers(true).await?;

  let unused = usage
    .images
    .iter()
    .filter(|image| {
      !is_image_in_use(&image.id, &image.repo_tags, &containers)
    })
    .map(|image| image.id.clone())
    .collect::<Vec<_>>();
  let mut origins = HashMap::new();
  let mut registries = HashMap::new();
  for (id, origin, registry) in image_origins(&api, unused).await? {
    origins.insert(id.clone(), origin);
    if let Some(registry) = registry {
      registries.insert(id, registry);
    }
  }

  let notes = image_notes(&usage.images, &containers);
  let mut items = waste(usage, &containers, &origins);
  for item in &mut items {
    if item.kind == DiskItemKind::Image {
      item.registry = registries.remove(&item.id);
    }
  }

  let info: DockerInfo = api.get("/info").await?;
  let disk = current_docker_disk(host, &info.docker_root_dir).await;
  Ok(ScanDiskResponse { disk, items, notes })
}

/// The origin of each image, and the registry of a pulled one. The
/// image lists don't have it.
async fn image_origins(
  api: &DockerApi,
  ids: Vec<String>,
) -> anyhow::Result<Vec<(String, ImageOrigin, Option<String>)>> {
  stream::iter(ids)
    .map(|id| async move {
      let path = format!("/images/{id}/json");
      let image = api
        .find::<InspectedImage>(&path)
        .await
        .context("Failed to inspect the unused images")?
        // Deleted since it was listed.
        .unwrap_or_default();
      let (origin, registry) = image_origin(&image);
      anyhow::Ok((id, origin, registry))
    })
    .buffered(INSPECTIONS)
    .try_collect()
    .await
}

/// The Docker API at one address.
pub struct DockerApi {
  client: reqwest::Client,
  /// What comes before the path of a request.
  base: String,
  /// As configured, for error messages.
  host: String,
  /// How long one answer may take.
  limit: Option<Duration>,
}

impl DockerApi {
  /// Doesn't send anything yet.
  pub fn connect(host: &str) -> anyhow::Result<DockerApi> {
    let client = reqwest::Client::builder()
      // The proxy of the environment is for the internet.
      .no_proxy()
      // Nothing here uses TLS. Without this, a system without root
      // certificates (a small container image) can't build a client.
      .tls_certs_only([])
      .connect_timeout(Duration::from_secs(10));
    let (client, base) = match host.split_once("://") {
      Some(("unix", path)) => {
        (client.unix_socket(path), String::from("http://docker"))
      }
      Some(("tcp", address)) => {
        (client, format!("http://{}", address.trim_end_matches('/')))
      }
      _ => {
        return Err(anyhow!(
          "Can't use the Docker at '{host}': only unix:// and tcp:// addresses are supported"
        ));
      }
    };
    Ok(DockerApi {
      client: client
        .build()
        .context("Failed to create the client for Docker")?,
      base,
      host: host.to_string(),
      limit: None,
    })
  }

  /// An answer which takes longer is an error.
  pub fn with_limit(mut self, limit: Duration) -> DockerApi {
    self.limit = Some(limit);
    self
  }

  /// Docker's answer, whatever its status. An error is a
  /// [reqwest::Error] and means that Docker didn't answer.
  async fn send(
    &self,
    method: Method,
    path: &str,
  ) -> anyhow::Result<(StatusCode, Vec<u8>)> {
    let failed =
      || format!("Request to Docker at {} failed: {path}", self.host);
    let mut request =
      self.client.request(method, format!("{}{path}", self.base));
    if let Some(limit) = self.limit {
      request = request.timeout(limit);
    }
    let response = request.send().await.with_context(failed)?;
    let status = response.status();
    let body = response.bytes().await.with_context(failed)?;
    Ok((status, body.into()))
  }

  /// The answer to a GET request, as Docker sent it. None when Docker
  /// doesn't have the object.
  async fn find_bytes(
    &self,
    path: &str,
  ) -> anyhow::Result<Option<Vec<u8>>> {
    let (status, body) = self.send(Method::GET, path).await?;
    if status == StatusCode::NOT_FOUND {
      return Ok(None);
    }
    if !status.is_success() {
      return Err(
        anyhow!("{status}: {}", String::from_utf8_lossy(&body))
          .context(format!(
            "Request to Docker at {} failed: {path}",
            self.host
          )),
      );
    }
    Ok(Some(body))
  }

  pub async fn get_bytes(
    &self,
    path: &str,
  ) -> anyhow::Result<Vec<u8>> {
    self.find_bytes(path).await?.with_context(|| {
      format!("Docker at {} doesn't know {path}", self.host)
    })
  }

  /// None when Docker doesn't have the object.
  pub async fn find<T: DeserializeOwned>(
    &self,
    path: &str,
  ) -> anyhow::Result<Option<T>> {
    self
      .find_bytes(path)
      .await?
      .map(|body| read_answer(path, &body))
      .transpose()
  }

  pub async fn get<T: DeserializeOwned>(
    &self,
    path: &str,
  ) -> anyhow::Result<T> {
    read_answer(path, &self.get_bytes(path).await?)
  }

  /// All containers, stopped ones included. The time each stopped
  /// one stopped is only there with `stop_times`: it takes an
  /// inspection of each.
  ///
  /// The volumes each uses are known, or this is an error: they must
  /// not look unused. An image which isn't known is left empty, and
  /// [classify::image_users] takes that for any image.
  pub async fn containers(
    &self,
    stop_times: bool,
  ) -> anyhow::Result<Vec<ContainerDetail>> {
    for attempt in 0..LISTINGS {
      if attempt > 0 {
        tokio::time::sleep(Duration::from_millis(200)).await;
      }
      let listed: Vec<RawContainer> =
        self.get("/containers/json?all=1").await?;
      let containers = stream::iter(listed)
        .map(|container| self.container_detail(container, stop_times))
        .buffered(INSPECTIONS)
        .try_collect::<Vec<_>>()
        .await?;
      // One which is gone may have been created again meanwhile, eg.
      // by compose, and use the same volumes: list again.
      if let Some(containers) = containers.into_iter().collect() {
        return Ok(containers);
      }
    }
    Err(anyhow!(
      "Containers were deleted each of the {LISTINGS} times they were listed"
    ))
  }

  /// None when the container was deleted since it was listed.
  async fn container_detail(
    &self,
    mut container: RawContainer,
    stop_time: bool,
  ) -> anyhow::Result<Option<ContainerDetail>> {
    let known =
      |mounts: &Vec<RawMount>| mounts.iter().all(RawMount::is_known);
    let mut mounts = container.mounts.take().filter(known);
    let mut finished_at = None;
    if mounts.is_none()
      || container.image_id.is_empty()
      || (stop_time && is_stopped(&container.state))
    {
      let path = format!("/containers/{}/json", container.id);
      let Some(inspected) =
        self.find::<InspectedContainer>(&path).await?
      else {
        return Ok(None);
      };
      // It may have been started since it was listed.
      container.state = inspected.state.status;
      finished_at = unix_ms(&inspected.state.finished_at);
      if container.image_id.is_empty() {
        container.image_id = inspected.image;
      }
      mounts = mounts.or(inspected.mounts.filter(known));
    }
    let mounts = mounts.with_context(|| {
      format!(
        "Docker doesn't tell which volumes container {} uses",
        container.id
      )
    })?;
    let mut mounted_images = Vec::new();
    for reference in mounts.iter().filter_map(RawMount::image) {
      mounted_images.push(
        self
          .mounted_image(reference, seconds_to_ms(container.created))
          .await?,
      );
    }
    let mut detail =
      ContainerDetail::new(container, &mounts, mounted_images);
    detail.finished_at = finished_at;
    Ok(Some(detail))
  }

  /// Which image a container created at `created_at` mounted by
  /// `reference`.
  async fn mounted_image(
    &self,
    reference: &str,
    created_at: Option<i64>,
  ) -> anyhow::Result<MountedImage> {
    if !is_image_reference(reference) {
      return Ok(MountedImage::default());
    }
    let path = format!("/images/{reference}/json");
    let Some(image) = self.find::<MountableImage>(&path).await?
    else {
      return Ok(MountedImage::default());
    };
    // An id or a digest always means the same image.
    let fixed = reference.contains("@sha256:")
      || bare_id(&image.id).starts_with(bare_id(reference));
    let certain = fixed
      || match (image.last_tagged(), created_at) {
        (Some(tagged), Some(created)) => tagged < created,
        _ => false,
      };
    Ok(MountedImage {
      id: Some(image.id),
      certain,
    })
  }
}

/// Whether `text` can be the tag, digest or id of an image, and is
/// safe to put in the path of a request.
fn is_image_reference(text: &str) -> bool {
  text.split('/').all(|part| {
    !matches!(part, "" | "." | "..")
      && part
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-:@[]".contains(c))
  })
}

fn read_answer<T: DeserializeOwned>(
  path: &str,
  body: &[u8],
) -> anyhow::Result<T> {
  serde_json::from_slice(body).with_context(|| {
    format!("Failed to read Docker's answer to {path}")
  })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerInfo {
  #[serde(default)]
  docker_root_dir: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct InspectedContainer {
  state: InspectedState,
  /// The id of its image. Empty when it isn't known.
  #[serde(default, deserialize_with = "known_image_id")]
  image: String,
  #[serde(default)]
  mounts: Option<Vec<RawMount>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct InspectedState {
  status: String,
  #[serde(default)]
  finished_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MountableImage {
  id: String,
  #[serde(default)]
  metadata: Option<ImageMetadata>,
  /// Only there when containerd stores the images.
  #[serde(default)]
  descriptor: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageMetadata {
  #[serde(default)]
  last_tag_time: Option<String>,
}

impl MountableImage {
  /// When it last got a tag, Unix timestamp in milliseconds. Docker's
  /// own image store doesn't count the tags of a pull, so only
  /// containerd's is believed.
  fn last_tagged(&self) -> Option<i64> {
    self.descriptor.as_ref()?;
    unix_ms(self.metadata.as_ref()?.last_tag_time.as_deref()?)
  }
}

/// Where an image came from, and the registry if it was pulled.
fn image_origin(
  image: &InspectedImage,
) -> (ImageOrigin, Option<String>) {
  let Some(identity) = &image.identity else {
    return (ImageOrigin::Unknown, None);
  };
  // Pulled wins over built: then it isn't the only copy.
  let pulled = identity.pull.as_ref().and_then(|pulls| pulls.first());
  if let Some(PulledFrom { repository }) = pulled {
    let registry = repository
      .split_once('/')
      .map(|(registry, _)| registry.to_string());
    return (ImageOrigin::Pulled, registry);
  }
  match &identity.build {
    Some(builds) if !builds.is_empty() => (ImageOrigin::Built, None),
    _ => (ImageOrigin::Unknown, None),
  }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct InspectedImage {
  /// Added in Docker 29.
  #[serde(default)]
  identity: Option<ImageIdentity>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageIdentity {
  #[serde(default)]
  pull: Option<Vec<PulledFrom>>,
  #[serde(default)]
  build: Option<Vec<serde::de::IgnoredAny>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PulledFrom {
  /// With the registry, eg. `docker.io/library/alpine`.
  #[serde(default)]
  repository: String,
}

/// The disk which holds the data of the Docker at `host`, as it is
/// now. None when that is another machine's, or can't be told.
async fn current_docker_disk(
  host: &str,
  root_dir: &str,
) -> Option<DockerDisk> {
  if !is_on_this_machine(host) {
    return None;
  }
  let mounts = std::fs::read_to_string("/proc/self/mounts").ok()?;
  let disks = stats_client().write().await.refresh_disks();
  docker_disk(root_dir, &mount_points(&mounts), &disks)
}

fn is_on_this_machine(host: &str) -> bool {
  match host.split_once("://") {
    Some(("unix", _)) => true,
    Some(("tcp", address)) => {
      let address = address.trim_end_matches('/');
      let name =
        address.rsplit_once(':').map_or(address, |(name, _)| name);
      name == "localhost"
        || name
          .trim_matches(['[', ']'])
          .parse::<IpAddr>()
          .is_ok_and(|ip| ip.is_loopback())
    }
    _ => false,
  }
}

/// The folders in `/proc/self/mounts`, which writes a space and the
/// like as `\040`.
fn mount_points(mounts: &str) -> Vec<PathBuf> {
  mounts
    .lines()
    .filter_map(|line| line.split(' ').nth(1))
    .map(|mount| {
      [
        ("\\040", " "),
        ("\\011", "\t"),
        ("\\012", "\n"),
        ("\\134", "\\"),
      ]
      .iter()
      .fold(mount.to_string(), |mount, (code, char)| {
        mount.replace(code, char)
      })
      .into()
    })
    .collect()
}

/// The disk of the agent's stats which holds `root_dir`: the longest
/// of all `mounts` which contains it. None when the stats leave that
/// one out, as the next one above it is another disk.
fn docker_disk(
  root_dir: &str,
  mounts: &[PathBuf],
  disks: &[SingleDiskUsage],
) -> Option<DockerDisk> {
  let bytes = |gb: f64| (gb * BYTES_PER_GB).round() as i64;
  let mount = mounts
    .iter()
    .filter(|mount| Path::new(root_dir).starts_with(mount))
    .max_by_key(|mount| mount.components().count())?;
  disks.iter().find(|disk| disk.mount == *mount).map(|disk| {
    DockerDisk {
      mount: disk.mount.display().to_string(),
      used_bytes: bytes(disk.used_gb),
      total_bytes: bytes(disk.total_gb),
    }
  })
}

/// A stand-in for Docker which answers what a test tells it to, and
/// the locks of the tests which use the throwaway one.
#[cfg(test)]
mod fake_docker {
  use std::{
    fs::File,
    sync::{Arc, Mutex},
  };

  use axum::{
    Router,
    http::{Method, StatusCode, Uri},
  };
  use serde_json::Value;

  /// Held by the tests which don't mind others at the same time, in
  /// this process or another.
  pub fn share_docker() -> File {
    let file = lock_file();
    file.lock_shared().unwrap();
    file
  }

  /// Held by a test which needs the throwaway Docker for itself.
  pub fn lock_docker() -> File {
    let file = lock_file();
    file.lock().unwrap();
    file
  }

  fn lock_file() -> File {
    let path = std::env::temp_dir().join("periphery-test-docker");
    File::create(path).unwrap()
  }

  pub struct FakeDocker {
    pub host: String,
    /// The requests it got, eg. `GET /info`.
    pub requests: Arc<Mutex<Vec<String>>>,
  }

  impl FakeDocker {
    /// `answer` gets the request, eg. `GET /info`, and how often it
    /// was asked before. None is a 404.
    pub async fn start(
      answer: impl Fn(&str, usize) -> Option<Value>
      + Clone
      + Send
      + Sync
      + 'static,
    ) -> FakeDocker {
      Self::start_with_status(move |request, before| {
        match answer(request, before) {
          Some(answer) => (200, answer),
          None => {
            (404, serde_json::json!({ "message": "not found" }))
          }
        }
      })
      .await
    }

    pub async fn start_with_status(
      answer: impl Fn(&str, usize) -> (u16, Value)
      + Clone
      + Send
      + Sync
      + 'static,
    ) -> FakeDocker {
      let requests = Arc::new(Mutex::new(Vec::<String>::new()));
      let log = requests.clone();
      let app = Router::new().fallback(
        move |method: Method, uri: Uri| async move {
          let request = format!("{method} {uri}");
          let mut log = log.lock().unwrap();
          let before =
            log.iter().filter(|known| **known == request).count();
          let (status, body) = answer(&request, before);
          log.push(request);
          (StatusCode::from_u16(status).unwrap(), body.to_string())
        },
      );
      let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
      let host = format!("tcp://{}", listener.local_addr().unwrap());
      tokio::spawn(async move { axum::serve(listener, app).await });
      FakeDocker { host, requests }
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::{Value, json};

  use super::{
    fake_docker::{FakeDocker, lock_docker},
    *,
  };

  #[tokio::test]
  async fn a_second_scan_or_cleanup_is_refused_while_one_runs() {
    static RUNNING: Mutex<()> = Mutex::const_new(());
    let first = run_alone(&RUNNING).unwrap();
    let e = run_alone(&RUNNING).unwrap_err();
    assert!(e.to_string().contains("already running"), "{e}");
    drop(first);
    // Also after one which panicked.
    let work = tokio::spawn(async {
      let _alone = run_alone(&RUNNING).unwrap();
      panic!("on purpose");
    });
    assert!(work.await.is_err());
    assert!(run_alone(&RUNNING).is_ok());
  }

  /// Both take the lock, before anything is asked of Docker.
  #[tokio::test]
  async fn scan_and_cleanup_exclude_each_other() {
    let _running = run_alone(&super::RUNNING).unwrap();
    for error in [
      scan().await.unwrap_err(),
      clean::clean(Vec::new()).await.unwrap_err(),
    ] {
      let error = error.to_string();
      assert!(error.contains("already running"), "{error}");
    }
  }

  /// The answer to a scan of a Docker with an image, a volume and
  /// `containers` as its list has them.
  fn one_of_each(request: &str, containers: Value) -> Option<Value> {
    let volume = json!({ "Name": "data",
      "CreatedAt": "2026-12-23T08:00:00Z" });
    let image = json!({ "Id": "sha256:app", "RepoTags": ["app:1"],
      "Created": 1, "Size": 10, "SharedSize": 0 });
    match request {
      "GET /system/df?verbose=1" => Some(json!({
        "Images": [image], "Volumes": [volume], "BuildCache": [],
        "Containers": containers,
      })),
      "GET /images/json" => Some(json!([image])),
      "GET /images/sha256:app/json" => Some(image),
      "GET /volumes" => Some(json!({ "Volumes": [volume] })),
      "GET /containers/json?all=1" => Some(containers),
      "GET /info" => Some(json!({})),
      _ => None,
    }
  }

  fn found(scan: ScanDiskResponse) -> Vec<(DiskItemKind, String)> {
    let mut found = scan
      .items
      .into_iter()
      .map(|item| (item.kind, item.id))
      .collect::<Vec<_>>();
    found.sort_by_key(|(kind, id)| (*kind as u8, id.clone()));
    found
  }

  /// Podman 3 lists every container with `"Mounts": null`.
  #[tokio::test]
  async fn mounts_left_out_of_the_list_are_asked_for() {
    let mounts = json!([
      { "Type": "volume", "Name": "data", "Destination": "/data" }
    ]);
    for listed in [
      json!({ "Id": "db", "ImageID": "app", "State": "running",
        "Mounts": null }),
      json!({ "Id": "db", "ImageID": "app", "State": "running" }),
      json!({ "Id": "db", "ImageID": "", "State": "running",
        "Mounts": mounts }),
      // A mount which doesn't say what it is.
      json!({ "Id": "db", "ImageID": "app", "State": "running",
        "Mounts": [{ "Destination": "/data" }] }),
    ] {
      let name = listed.to_string();
      let mounts = mounts.clone();
      let docker = FakeDocker::start(move |request, _| {
        if request == "GET /containers/db/json" {
          return Some(json!({
            "Image": "sha256:app", "Mounts": mounts,
            "State": { "Status": "running" },
          }));
        }
        one_of_each(request, json!([listed]))
      })
      .await;
      let scan = scan_host(&docker.host).await.unwrap();
      assert_eq!(found(scan), [], "{name}");
    }
  }

  #[tokio::test]
  async fn a_container_whose_volumes_stay_unknown_fails_the_scan() {
    for (image, mounts) in [
      ("sha256:app", Value::Null),
      ("sha256:app", json!([{ "Type": "volume" }])),
      ("", Value::Null),
    ] {
      let docker = FakeDocker::start(move |request, _| {
        if request == "GET /containers/db/json" {
          return Some(json!({
            "Image": image, "Mounts": mounts,
            "State": { "Status": "running" },
          }));
        }
        let listed = json!([{ "Id": "db", "State": "running" }]);
        one_of_each(request, listed)
      })
      .await;
      let error = scan_host(&docker.host).await.unwrap_err();
      assert!(format!("{error:#}").contains("container db"));
    }
  }

  /// Podman's pods and `--rootfs` have containers without an image.
  /// Podman 4 and later writes `sha256:` before the id it doesn't have.
  #[tokio::test]
  async fn a_container_with_an_unknown_image_hides_only_the_images() {
    for (state, id) in [
      ("running", ""),
      ("exited", ""),
      ("running", "sha256:"),
      ("exited", "sha256:"),
    ] {
      let docker = FakeDocker::start(move |request, _| {
        if request == "GET /containers/pod/json" {
          return Some(json!({ "Image": id, "Mounts": [],
            "State": { "Status": state } }));
        }
        let listed = json!([{ "Id": "pod", "Names": ["/my-pod"],
          "ImageID": id, "State": state, "Mounts": [] }]);
        one_of_each(request, listed)
      })
      .await;
      let scan = scan_host(&docker.host).await.unwrap();
      assert_eq!(
        scan.notes,
        [
          "Images are left out, because Docker doesn't tell which image these containers use: my-pod"
        ]
      );
      let mut expected =
        vec![(DiskItemKind::Volume, "data".to_string())];
      if state == "exited" {
        expected
          .insert(0, (DiskItemKind::Container, "pod".to_string()));
      }
      assert_eq!(found(scan), expected);
    }
  }

  #[tokio::test]
  async fn a_moved_tag_of_a_mounted_image_is_noted() {
    let scan = |state: &'static str, reference: &'static str| async move {
      let docker = FakeDocker::start(move |request, _| {
        let listed = json!([{ "Id": "web", "Names": ["/web"],
          "ImageID": "sha256:other", "State": state,
          "Mounts": [{ "Type": "image", "Name": reference }] }]);
        if request == "GET /containers/web/json" {
          return Some(json!({ "State": { "Status": state } }));
        }
        one_of_each(request, listed)
      })
      .await;
      scan_host(&docker.host).await.unwrap()
    };
    let moved = scan("running", "model:gone").await;
    assert_eq!(
      moved.notes,
      [
        "Images are left out, because these containers have an image mounted by a name which may mean another one by now: web"
      ]
    );
    let image = (DiskItemKind::Image, "sha256:app".to_string());
    assert!(!found(moved).contains(&image));
    // Nothing is left out, so nothing is said.
    let stopped = scan("exited", "model:gone").await;
    assert_eq!(stopped.notes, [""; 0]);
    assert!(found(stopped).contains(&image));
    let used = scan("running", "sha256:app").await;
    assert_eq!(used.notes, [""; 0]);
  }

  #[tokio::test]
  async fn untagged_images_left_out_for_a_mount_are_noted() {
    // The scan of an image with `tag`, and of a container in `state`
    // which was created from the image `own` and mounts another one.
    let scan = |tag: &'static str,
                state: &'static str,
                own: &'static str| async move {
      let docker = FakeDocker::start(move |request, _| {
        match request {
          "GET /containers/web/json" => {
            return Some(json!({ "State": { "Status": state } }));
          }
          "GET /images/sha256:model/json" => {
            return Some(json!({ "Id": "sha256:model" }));
          }
          _ => {}
        }
        let listed = json!([{ "Id": "web", "Names": ["/web"],
          "ImageID": own, "State": state,
          "Mounts": [{ "Type": "image", "Name": "sha256:model" }] }]);
        let answer = one_of_each(request, listed)?.to_string();
        serde_json::from_str(&answer.replace("app:1", tag)).unwrap()
      })
      .await;
      let scan = scan_host(&docker.host).await.unwrap();
      let notes = scan.notes.clone();
      let image = (DiskItemKind::Image, "sha256:app".to_string());
      (found(scan).contains(&image), notes)
    };
    let none = "<none>:<none>";
    let note = "Untagged images are left out, because these containers have an image mounted, which may be one of them: web";
    assert_eq!(
      scan(none, "running", "sha256:own").await,
      (false, vec![note.to_string()])
    );
    // Nothing is left out because of the mount.
    for (tag, state, own, listed) in [
      ("app:1", "running", "sha256:own", true),
      (none, "exited", "sha256:own", true),
      (none, "running", "sha256:app", false),
    ] {
      assert_eq!(scan(tag, state, own).await, (listed, vec![]));
    }
  }

  /// The user's own text is all Docker keeps of an image mount.
  #[tokio::test]
  async fn a_mounted_image_is_found_by_every_spelling() {
    let app = "a".repeat(64);
    let mounted =
      |reference: &str, tagged: &str, name_field: bool| {
        let mount = if name_field {
          json!({ "Type": "image", "Name": reference,
          "Source": "/var/lib/docker/rootfs/x" })
        } else {
          // Podman
          json!({ "Type": "image", "Source": reference })
        };
        let tagged = tagged.to_string();
        let app = app.clone();
        async move {
          let docker = FakeDocker::start(move |request, _| {
            let image = json!({ "Id": format!("sha256:{app}"),
            "RepoTags": ["alpine:3.20"], "Descriptor": {},
            "Metadata": { "LastTagTime": tagged } });
            let spellings = [
              "alpine:3.20",
              "docker.io/library/alpine:3.20",
              &format!("alpine@sha256:{app}"),
              &format!("sha256:{app}"),
              &app[..12],
            ]
            .map(|name| format!("GET /images/{name}/json"));
            if spellings.iter().any(|name| name == request) {
              return Some(image);
            }
            let containers = json!([{
              "Id": "web", "ImageID": "sha256:other",
              "State": "running", "Created": 1798012800,
              "Mounts": [mount],
            }]);
            one_of_each(request, containers)
          })
          .await;
          let api = DockerApi::connect(&docker.host).unwrap();
          let containers = api.containers(false).await.unwrap();
          let uses = |id: &str| {
            let tags = ["some:1".to_string()];
            let id = format!("sha256:{id}");
            is_image_in_use(&id, &tags, &containers)
          };
          (uses(&"a".repeat(64)), uses(&"b".repeat(64)))
        }
      };
    // 1798012800 is 08:00:00 of that day.
    let (before, after) =
      ("2026-12-23T07:59:59Z", "2026-12-23T08:00:00Z");
    let digest = format!("alpine@sha256:{app}");
    let id = format!("sha256:{app}");
    for reference in [
      "alpine:3.20",
      "docker.io/library/alpine:3.20",
      &digest,
      &id,
      &app[..12],
    ] {
      for name_field in [true, false] {
        assert_eq!(
          mounted(reference, before, name_field).await,
          (true, false),
          "{reference}"
        );
      }
    }
    // Tagged since the container was created: the mounted one may be
    // any image.
    for tag in ["alpine:3.20", "docker.io/library/alpine:3.20"] {
      for time in [after, "0001-01-01T00:00:00Z", ""] {
        assert_eq!(mounted(tag, time, true).await, (true, true));
      }
    }
    // Nor does a digest or an id move.
    for fixed in [&digest, &id] {
      assert_eq!(mounted(fixed, after, true).await, (true, false));
    }
    // No image has the name anymore, or it can't be asked for.
    for gone in ["alpine:3.19", "../info", "a?b=c"] {
      assert_eq!(mounted(gone, before, true).await, (true, true));
    }
  }

  /// `docker compose up` deletes a stopped container and creates it
  /// again with the same volumes.
  #[tokio::test]
  async fn a_container_recreated_while_listed_keeps_its_volume() {
    let docker = FakeDocker::start(|request, before| {
      let container = |id: &str| {
        json!([{ "Id": id, "ImageID": "sha256:app",
          "State": "exited",
          "Mounts": [{ "Type": "volume", "Name": "data" }] }])
      };
      match (request, before) {
        ("GET /containers/json?all=1", 1..) => {
          one_of_each(request, container("new"))
        }
        ("GET /containers/new/json", _) => Some(json!({
          "Image": "sha256:app",
          "State": { "Status": "running" },
        })),
        // "old" is a 404
        _ => one_of_each(request, container("old")),
      }
    })
    .await;
    let scan = scan_host(&docker.host).await.unwrap();
    assert_eq!(found(scan), []);
  }

  #[tokio::test]
  async fn containers_which_keep_vanishing_fail_the_scan() {
    let docker = FakeDocker::start(|request, _| {
      let listed = json!([{ "Id": "job", "ImageID": "sha256:app",
        "State": "exited", "Mounts": [] }]);
      one_of_each(request, listed)
    })
    .await;
    assert!(scan_host(&docker.host).await.is_err());
  }

  /// Podman's answers from start to end. Its disk usage doesn't say
  /// which volumes and images are used, and calls a created container
  /// "configured".
  #[tokio::test]
  async fn a_podman_scan_finds_only_what_is_unused() {
    let podman: Value = serde_json::from_slice(include_bytes!(
      "../../tests/fixtures/df-podman.json"
    ))
    .unwrap();
    let image = "a".repeat(64);
    let stopped = "c".repeat(64);
    let created = "d".repeat(64);
    // The state of the second container, and the volume of the first.
    let scan = |state: &'static str, volume: &'static str| {
      let mut podman = podman.clone();
      let (image, stopped, created) =
        (image.clone(), stopped.clone(), created.clone());
      async move {
        // An image which nothing uses.
        let unused = json!({ "Id": "b".repeat(64),
          "RepoTags": ["2"], "Size": 5, "SharedSize": 0 });
        podman["Images"].as_array_mut().unwrap().push(unused);
        let docker = FakeDocker::start(move |request, _| {
          let inspected = |status: &str, mounts: Value| {
            json!({ "Image": format!("sha256:{image}"),
              "State": { "Status": status,
                "FinishedAt": "2026-12-23T08:00:00Z" },
              "Mounts": mounts })
          };
          match request {
            "GET /system/df?verbose=1" => Some(podman.clone()),
            "GET /images/json" => Some(json!([
              { "Id": format!("sha256:{image}"),
                "RepoTags": ["localhost/app:1", "localhost/app:2"] },
              { "Id": format!("sha256:{}", "b".repeat(64)),
                "RepoTags": ["localhost/old:2"] },
            ])),
            "GET /volumes" => Some(json!({ "Volumes": [
              { "Name": "app-attached",
                "CreatedAt": "2026-12-23T08:00:23+03:00" },
              { "Name": "runner-abc-cache-def",
                "CreatedAt": "2026-12-23T08:00:23+03:00" },
            ]})),
            "GET /containers/json?all=1" => {
              let mut containers = podman["Containers"].clone();
              containers[1]["State"] = json!(state);
              Some(containers)
            }
            "GET /info" => Some(json!({})),
            _ if request.contains(&stopped) => Some(inspected(
              "exited",
              json!([{ "Type": "volume", "Name": volume }]),
            )),
            _ if request.contains(&created) => {
              Some(inspected(state, json!([])))
            }
            _ => None,
          }
        })
        .await;
        found(scan_host(&docker.host).await.unwrap())
      }
    };
    use DiskItemKind::*;
    let item = |kind, id: &str| (kind, id.to_string());
    let unused = "b".repeat(64);
    assert_eq!(
      scan("running", "app-attached").await,
      [
        item(Container, &stopped),
        item(Image, &unused),
        item(CiCache, "runner-abc-cache-def"),
      ]
    );
    // An unknown state counts as in use.
    assert_eq!(
      scan("configured", "runner-abc-cache-def").await,
      [
        item(Container, &stopped),
        item(Image, &unused),
        item(Volume, "app-attached"),
      ]
    );
    assert_eq!(
      scan("exited", "app-attached").await,
      [
        item(Container, &stopped),
        item(Container, &created),
        item(Image, &image),
        item(Image, &unused),
        item(CiCache, "runner-abc-cache-def"),
      ]
    );
  }

  #[test]
  fn only_a_docker_here_has_its_disk_here() {
    for here in [
      "unix:///var/run/docker.sock",
      "tcp://127.0.0.1:2375",
      "tcp://localhost:2375/",
      "tcp://[::1]:2375",
      "tcp://localhost",
    ] {
      assert!(is_on_this_machine(here), "{here}");
    }
    for elsewhere in [
      "tcp://10.0.0.7:2375",
      "tcp://docker-proxy:2375",
      "tcp://localhost.example.com:2375",
      "tcp://[2001:db8::1]:2375",
      "ssh://localhost",
      "",
    ] {
      assert!(!is_on_this_machine(elsewhere), "{elsewhere}");
    }
  }

  #[test]
  fn an_images_identity_tells_its_origin() {
    let origin =
      |json: &str| image_origin(&serde_json::from_str(json).unwrap());
    let pulled = |registry: &str| {
      (ImageOrigin::Pulled, Some(registry.to_string()))
    };
    assert_eq!(
      origin(
        r#"{"Identity":{"Pull":[{"Repository":"docker.io/library/alpine"}]}}"#
      ),
      pulled("docker.io")
    );
    assert_eq!(
      origin(
        r#"{"Identity":{"Pull":[{"Repository":"localhost:5000/app"}]}}"#
      ),
      pulled("localhost:5000")
    );
    assert_eq!(
      origin(
        r#"{"Identity":{"Build":[{"Ref":"mk2n","CreatedAt":"2026-12-23T08:00:23Z"}]}}"#
      ),
      (ImageOrigin::Built, None)
    );
    // No identity, whatever the digests say.
    for json in [
      r#"{"RepoDigests":["docker.io/library/alpine@sha256:d9e8"]}"#,
      r#"{"Identity":null}"#,
      r#"{"Identity":{}}"#,
      r#"{"Identity":{"Pull":[],"Build":null}}"#,
    ] {
      assert_eq!(
        origin(json),
        (ImageOrigin::Unknown, None),
        "{json}"
      );
    }
  }

  #[test]
  fn the_longest_mount_holds_dockers_data() {
    let disk = |mount: &str, total_gb: f64| SingleDiskUsage {
      mount: mount.into(),
      used_gb: total_gb / 2.0,
      total_gb,
      file_system: "ext4".to_string(),
    };
    let disks =
      [disk("/", 1.0), disk("/data", 4.0), disk("/data2", 8.0)];
    let mounts = mount_points(
      "/dev/sda / ext4 rw 0 0\n\
       proc /proc proc rw 0 0\n\
       /dev/sdb /data ext4 rw 0 0\n\
       /dev/sdc /data2 ext4 rw 0 0\n\
       /dev/sdd /with\\040space ext4 rw 0 0\n",
    );
    assert_eq!(mounts[4], Path::new("/with space"));
    let gb = 1024 * 1024 * 1024;
    assert_eq!(
      docker_disk("/data/docker", &mounts, &disks),
      Some(DockerDisk {
        mount: "/data".to_string(),
        used_bytes: 2 * gb,
        total_bytes: 4 * gb,
      })
    );
    let mount = |root_dir: &str, disks: &[SingleDiskUsage]| {
      docker_disk(root_dir, &mounts, disks).map(|disk| disk.mount)
    };
    assert_eq!(
      mount("/var/lib/docker", &disks),
      Some("/".to_string())
    );
    // The config hides Docker's own disk: not the one above it.
    assert_eq!(mount("/data/docker", &disks[..1]), None);
    assert_eq!(mount("/with space/docker", &disks), None);
    assert_eq!(mount("", &disks), None);
  }

  /// Compares a scan with what the daemon itself counts as unused,
  /// and prints it, to be held against `docker system df -v`.
  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn a_scan_agrees_with_docker() {
    let _alone = lock_docker();
    let host = std::env::var("KOMODO_TEST_DOCKER_HOST").unwrap();
    let scan = scan_host(&host).await.unwrap();
    println!("{host}\ndisk: {:?}", scan.disk);
    for item in &scan.items {
      println!(
        "{:?} | {} | count {} | {} bytes | tags {:?} | project {:?} | created {:?} | last used {:?} | blocked by {} | {:?} {}",
        item.kind,
        item.name,
        item.count,
        item.bytes,
        item.tags,
        item.project,
        item.created_at,
        item.last_used_at,
        item.blocked_by.len(),
        item.origin,
        item.registry.as_deref().unwrap_or("-"),
      );
    }

    let api = DockerApi::connect(&host).unwrap();
    let volumes: serde_json::Value =
      api.get("/system/df?type=volume&verbose=1").await.unwrap();
    let volumes =
      [&volumes["Volumes"], &volumes["VolumeUsage"]["Items"]]
        .into_iter()
        .find_map(|volumes| volumes.as_array().cloned())
        .unwrap_or_default();
    let mut unattached = volumes
      .iter()
      .filter(|volume| volume["UsageData"]["RefCount"] == 0)
      .map(|volume| {
        (
          volume["Name"].as_str().unwrap().to_string(),
          volume["UsageData"]["Size"].as_i64().unwrap(),
        )
      })
      .collect::<Vec<_>>();
    let mut found = scan
      .items
      .iter()
      .filter(|item| {
        matches!(
          item.kind,
          DiskItemKind::Volume | DiskItemKind::CiCache
        )
      })
      .map(|item| (item.id.clone(), item.bytes))
      .collect::<Vec<_>>();
    unattached.sort();
    found.sort();
    assert_eq!(found, unattached);
  }
}
