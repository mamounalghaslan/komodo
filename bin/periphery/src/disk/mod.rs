//! What Docker keeps on the disk without using it.
//!
//! The Docker API is asked directly here and not with bollard: its
//! disk usage reads only the newest answer format, and takes an
//! older one for "nothing found".

use std::{collections::HashMap, path::Path, time::Duration};

use anyhow::{Context, anyhow};
use futures_util::{StreamExt, TryStreamExt, stream};
use komodo_client::entities::{
  disk_scan::{DiskItemKind, DockerDisk, ImageOrigin},
  stats::SingleDiskUsage,
};
use periphery_client::api::disk::ScanDiskResponse;
use reqwest::StatusCode;
use serde::{Deserialize, de::DeserializeOwned};

use crate::{state::stats_client, stats::BYTES_PER_GB};

pub mod classify;
pub mod usage;

use classify::{ContainerDetail, image_users, is_in_use, waste};
use usage::{RawContainer, disk_usage, unix_ms};

/// Measuring the volumes of a big disk takes minutes. This only ends
/// a scan which hangs.
const SCAN_LIMIT: Duration = Duration::from_secs(30 * 60);
/// Where Docker listens when nothing else is configured.
const DEFAULT_DOCKER_HOST: &str = "unix:///var/run/docker.sock";
/// How many objects are inspected at the same time.
const INSPECTIONS: usize = 8;

/// Scans the Docker which the agent monitors.
pub async fn scan() -> anyhow::Result<ScanDiskResponse> {
  let host = bollard::context::resolve_host(DEFAULT_DOCKER_HOST)
    .context("Failed to find the address of Docker")?;
  tokio::time::timeout(SCAN_LIMIT, scan_host(&host))
    .await
    .context("Docker didn't finish measuring its disk usage within 30 minutes")?
}

async fn scan_host(host: &str) -> anyhow::Result<ScanDiskResponse> {
  let usage = disk_usage(host).await?;
  let api = DockerApi::connect(host)?;
  // Listed after the measurement, which can take minutes: a container
  // started meanwhile counts.
  let containers = with_stop_times(&api, api.containers().await?)
    .await
    .context("Failed to inspect the stopped containers")?;

  let unused = usage
    .images
    .iter()
    .filter(|image| {
      !image_users(&image.id, &image.repo_tags, &containers)
        .any(is_in_use)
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

  let mut items = waste(usage, &containers, &origins);
  for item in &mut items {
    if item.kind == DiskItemKind::Image {
      item.registry = registries.remove(&item.id);
    }
  }

  let info: DockerInfo = api.get("/info").await?;
  let disk = docker_disk(
    &info.docker_root_dir,
    &stats_client().read().await.stats.disks,
  );
  Ok(ScanDiskResponse { disk, items })
}

/// The containers with the time each stopped one stopped, which only
/// its inspection has. One deleted since it was listed is left out.
async fn with_stop_times(
  api: &DockerApi,
  containers: Vec<ContainerDetail>,
) -> anyhow::Result<Vec<ContainerDetail>> {
  stream::iter(containers)
    .map(|mut container| async move {
      if is_in_use(&container) {
        return Ok(Some(container));
      }
      let path = format!("/containers/{}/json", container.id);
      let Some(inspected) =
        api.find::<InspectedContainer>(&path).await?
      else {
        return Ok(None);
      };
      container.finished_at = unix_ms(&inspected.state.finished_at);
      // It may have been started since it was listed.
      container.state = inspected.state.status;
      anyhow::Ok(Some(container))
    })
    .buffered(INSPECTIONS)
    .try_filter_map(|container| async { Ok(container) })
    .try_collect()
    .await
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
          "Can't scan the Docker at '{host}': only unix:// and tcp:// addresses are supported"
        ));
      }
    };
    Ok(DockerApi {
      client: client
        .build()
        .context("Failed to create the client for Docker")?,
      base,
      host: host.to_string(),
    })
  }

  /// The answer to a GET request, as Docker sent it. None when Docker
  /// doesn't have the object.
  async fn find_bytes(
    &self,
    path: &str,
  ) -> anyhow::Result<Option<Vec<u8>>> {
    let failed =
      || format!("Request to Docker at {} failed: {path}", self.host);
    let response = self
      .client
      .get(format!("{}{path}", self.base))
      .send()
      .await
      .with_context(failed)?;
    let status = response.status();
    let body = response.bytes().await.with_context(failed)?;
    if status == StatusCode::NOT_FOUND {
      return Ok(None);
    }
    if !status.is_success() {
      return Err(
        anyhow!("{status}: {}", String::from_utf8_lossy(&body))
          .context(failed()),
      );
    }
    Ok(Some(body.into()))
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

  /// All containers, stopped ones included, without their stop time.
  pub async fn containers(
    &self,
  ) -> anyhow::Result<Vec<ContainerDetail>> {
    let containers: Vec<RawContainer> =
      self.get("/containers/json?all=1").await?;
    Ok(containers.into_iter().map(Into::into).collect())
  }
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
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct InspectedState {
  status: String,
  #[serde(default)]
  finished_at: String,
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

/// The disk of the agent's stats which holds `root_dir`: the longest
/// mount which contains it.
fn docker_disk(
  root_dir: &str,
  disks: &[SingleDiskUsage],
) -> Option<DockerDisk> {
  let bytes = |gb: f64| (gb * BYTES_PER_GB).round() as i64;
  disks
    .iter()
    .filter(|disk| Path::new(root_dir).starts_with(&disk.mount))
    .max_by_key(|disk| disk.mount.components().count())
    .map(|disk| DockerDisk {
      mount: disk.mount.display().to_string(),
      used_bytes: bytes(disk.used_gb),
      total_bytes: bytes(disk.total_gb),
    })
}

#[cfg(test)]
mod tests {
  use super::*;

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
    let gb = 1024 * 1024 * 1024;
    assert_eq!(
      docker_disk("/data/docker", &disks),
      Some(DockerDisk {
        mount: "/data".to_string(),
        used_bytes: 2 * gb,
        total_bytes: 4 * gb,
      })
    );
    let mount = |root_dir: &str, disks: &[SingleDiskUsage]| {
      docker_disk(root_dir, disks).map(|disk| disk.mount)
    };
    assert_eq!(
      mount("/var/lib/docker", &disks),
      Some("/".to_string())
    );
    assert_eq!(mount("/var/lib/docker", &disks[1..]), None);
    assert_eq!(mount("", &disks), None);
  }

  /// Compares a scan with what the daemon itself counts as unused,
  /// and prints it, to be held against `docker system df -v`.
  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn a_scan_agrees_with_docker() {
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
