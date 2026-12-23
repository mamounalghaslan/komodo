//! Deletes unused Docker data by id.
//!
//! The items come from a scan which may be days old, so each is
//! checked again right before it is deleted, by the rules of the scan.
//! Whatever can't be checked is not deleted. Docker is never told to
//! force anything: what it refuses stays.

use std::{cmp::Reverse, time::Duration};

use anyhow::{Context, anyhow};
use komodo_client::entities::disk_scan::DiskItemKind;
use periphery_client::api::disk::{
  CleanDiskResponse, CleanItem, CleanOutcome, CleanResult,
};
use reqwest::{Method, StatusCode};
use serde::Deserialize;

use super::{
  DockerApi, DockerInfo,
  classify::{BUILD_CACHE_ID, image_users, is_in_use, volume_users},
  current_docker_disk, docker_host, is_image_reference,
  usage::{RawVolume, bare_id, unix_ms},
};

/// Deleting a big image or the build cache can take minutes. This
/// only ends a request which hangs.
const ANSWER_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Deletes from the Docker which the agent monitors.
pub async fn clean(
  items: Vec<CleanItem>,
) -> anyhow::Result<CleanDiskResponse> {
  clean_host(&docker_host()?, items).await
}

async fn clean_host(
  host: &str,
  items: Vec<CleanItem>,
) -> anyhow::Result<CleanDiskResponse> {
  let api = DockerApi::connect(host)?.with_limit(ANSWER_LIMIT);
  Ok(clean_with(&api, items).await)
}

/// Not a [Result]: once something may be deleted, what happened to
/// each item must reach the caller.
async fn clean_with(
  api: &DockerApi,
  mut items: Vec<CleanItem>,
) -> CleanDiskResponse {
  // Why nothing more is tried, once Docker doesn't answer.
  let mut stopped = None;
  let root_dir = match api.get::<DockerInfo>("/info").await {
    Ok(info) => info.docker_root_dir,
    Err(error) => {
      if is_no_answer(&error) {
        stopped = Some(format!("{error:#}"));
      }
      String::new()
    }
  };
  let free_bytes = async || {
    current_docker_disk(&api.host, &root_dir)
      .await
      .map(|disk| disk.total_bytes - disk.used_bytes)
  };
  let free_before = free_bytes().await;

  // Containers first, as they keep images and volumes. The newest
  // image first, as it may be built on an older one.
  items.sort_by_key(|item| {
    let kind = match item.kind {
      DiskItemKind::Container => 0,
      DiskItemKind::Image => 1,
      DiskItemKind::Volume | DiskItemKind::CiCache => 2,
      DiskItemKind::BuildCache => 3,
    };
    (kind, Reverse(item.created_at))
  });
  let mut results = Vec::with_capacity(items.len());
  for item in items {
    let outcome = if !is_id(item.kind, &item.id) {
      CleanOutcome::Failed {
        error: format!("'{}' is not an id of a scan", item.id),
      }
    } else if let Some(error) = &stopped {
      CleanOutcome::Failed {
        error: format!(
          "Not tried, as Docker stopped answering: {error}"
        ),
      }
    } else {
      delete_if_unused(api, &item).await.unwrap_or_else(|error| {
        let text = format!("{error:#}");
        if is_no_answer(&error) {
          stopped = Some(text.clone());
        }
        CleanOutcome::Failed { error: text }
      })
    };
    tracing::info!(
      "Disk cleanup | {:?} {} | {outcome:?}",
      item.kind,
      item.id
    );
    results.push(CleanResult {
      kind: item.kind,
      id: item.id,
      outcome,
    });
  }

  CleanDiskResponse {
    results,
    free_before,
    free_after: free_bytes().await,
  }
}

/// Whether Docker can't be reached or didn't answer in time, and not
/// just refused something.
fn is_no_answer(error: &anyhow::Error) -> bool {
  error.is::<reqwest::Error>()
}

/// Whether `id` is what a scan has for this kind. Anything else could
/// mean another object by now (a name, a short id), or change what is
/// asked of Docker (`a?force=true`).
fn is_id(kind: DiskItemKind, id: &str) -> bool {
  let is_hash = |id: &str| {
    id.len() == 64
      && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
  };
  match kind {
    DiskItemKind::Container => is_hash(id),
    DiskItemKind::Image => is_hash(bare_id(id)),
    DiskItemKind::Volume | DiskItemKind::CiCache => {
      id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
          .chars()
          .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    }
    DiskItemKind::BuildCache => id == BUILD_CACHE_ID,
  }
}

async fn delete_if_unused(
  api: &DockerApi,
  item: &CleanItem,
) -> anyhow::Result<CleanOutcome> {
  match item.kind {
    DiskItemKind::Container => clean_container(api, &item.id).await,
    DiskItemKind::Image => clean_image(api, &item.id).await,
    DiskItemKind::Volume | DiskItemKind::CiCache => {
      clean_volume(api, &item.id, item.created_at).await
    }
    DiskItemKind::BuildCache => clean_build_cache(api).await,
  }
}

async fn clean_container(
  api: &DockerApi,
  id: &str,
) -> anyhow::Result<CleanOutcome> {
  let containers = api.containers(false).await?;
  let Some(container) =
    containers.iter().find(|container| container.id == id)
  else {
    return Ok(CleanOutcome::AlreadyGone);
  };
  if is_in_use(container) {
    return Ok(CleanOutcome::InUse {
      by: container.name.clone(),
    });
  }
  // `v` would delete its volumes without a name too.
  delete(api, &format!("/containers/{id}?force=false&v=false")).await
}

async fn clean_image(
  api: &DockerApi,
  id: &str,
) -> anyhow::Result<CleanOutcome> {
  let mut removed = Vec::new();
  let result = delete_image(api, id, &mut removed).await;
  if removed.is_empty() {
    return result;
  }
  // The image may have stayed without its tags.
  let removed =
    format!("these tags are already removed: {}", removed.join(", "));
  match result {
    Ok(CleanOutcome::InUse { by }) => Ok(CleanOutcome::InUse {
      by: format!("{by} ({removed})"),
    }),
    // It was there when its first tag was removed.
    Ok(CleanOutcome::AlreadyGone) => Ok(CleanOutcome::Deleted),
    Err(error) => Err(error.context(removed)),
    result => result,
  }
}

/// Removes the tags one by one, and with the last one the image.
/// Docker itself only protects the last tag of an image in use, so all
/// is checked again before each. `removed` gets the removed tags.
async fn delete_image(
  api: &DockerApi,
  id: &str,
  removed: &mut Vec<String>,
) -> anyhow::Result<CleanOutcome> {
  let path = format!("/images/{id}/json");
  // The tags it had at last. An untagged image counts as used more
  // easily, which this must not cause half way.
  let mut tags = Vec::new();
  let mut tried = Vec::new();
  loop {
    let Some(image) = api.find::<TaggedImage>(&path).await? else {
      return Ok(CleanOutcome::AlreadyGone);
    };
    if bare_id(&image.id) != bare_id(id) {
      return Err(anyhow!("Docker answered with image {}", image.id));
    }
    let mut references = image.references();
    if tried.is_empty() && !references.is_empty() {
      // Docker would remove the tags, but keep the image.
      let images: Vec<ListedImage> =
        api.get("/images/json?all=1").await?;
      if images
        .iter()
        .any(|image| bare_id(&image.parent_id) == bare_id(id))
      {
        return Err(anyhow!(
          "Other images are built on it, delete those first"
        ));
      }
    }
    if let Some(repo_tags) =
      image.repo_tags.filter(|tags| !tags.is_empty())
    {
      tags = repo_tags;
    }
    let containers = api.containers(false).await?;
    // Stopped ones too: Docker keeps the image for them.
    if let Some(user) = image_users(id, &tags, &containers).next() {
      return Ok(CleanOutcome::InUse {
        by: user.name.clone(),
      });
    }
    references.retain(|reference| !tried.contains(reference));
    let Some(reference) = references.into_iter().next() else {
      return delete(api, &format!("/images/{id}?force=false")).await;
    };
    if !is_image_reference(&reference) {
      return Err(anyhow!("Can't remove its tag '{reference}'"));
    }
    let path = format!("/images/{reference}?force=false");
    if delete(api, &path).await? == CleanOutcome::Deleted {
      removed.push(reference.clone());
    }
    tried.push(reference);
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TaggedImage {
  id: String,
  #[serde(default)]
  repo_tags: Option<Vec<String>>,
  #[serde(default)]
  repo_digests: Option<Vec<String>>,
}

impl TaggedImage {
  /// All names Docker keeps the image by: its tags, and the digests
  /// it was pulled by without a tag. The digest of a repository with
  /// a tag goes with that tag.
  fn references(&self) -> Vec<String> {
    let named = |names: &Option<Vec<String>>| {
      names
        .iter()
        .flatten()
        // How Docker writes "none" in places.
        .filter(|name| !name.contains("<none>"))
        .cloned()
        .collect::<Vec<_>>()
    };
    let mut references = named(&self.repo_tags);
    let digests = named(&self.repo_digests)
      .into_iter()
      .filter(|digest| {
        let repository = digest.split('@').next();
        !references.iter().any(|tag| {
          tag == digest
            || tag.rsplit_once(':').map(|(name, _)| name)
              == repository
        })
      })
      .collect::<Vec<_>>();
    references.extend(digests);
    references
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListedImage {
  /// The image it was built on, if Docker knows it.
  #[serde(default)]
  parent_id: String,
}

async fn clean_volume(
  api: &DockerApi,
  name: &str,
  created_at: Option<i64>,
) -> anyhow::Result<CleanOutcome> {
  let created_at = created_at.context(
    "The scan has no creation time for it, so it can't be told from a newer volume with the same name",
  )?;
  let path = format!("/volumes/{name}");
  let Some(volume) = api.find::<RawVolume>(&path).await? else {
    return Ok(CleanOutcome::AlreadyGone);
  };
  let containers = api.containers(false).await?;
  if let Some(user) = volume_users(name, &containers).next() {
    return Ok(CleanOutcome::InUse {
      by: user.name.clone(),
    });
  }
  let now = unix_ms(&volume.created_at)
    .context("Docker doesn't tell when it was created")?;
  if volume.name != name || now != created_at {
    return Ok(CleanOutcome::Changed);
  }
  delete(api, &format!("{path}?force=false")).await
}

/// Docker leaves out what a running build uses.
async fn clean_build_cache(
  api: &DockerApi,
) -> anyhow::Result<CleanOutcome> {
  #[derive(Deserialize)]
  #[serde(rename_all = "PascalCase")]
  struct Pruned {
    #[serde(default)]
    caches_deleted: Option<Vec<String>>,
    #[serde(default)]
    space_reclaimed: i64,
  }
  let (status, body) =
    api.send(Method::POST, "/build/prune?all=true").await?;
  if !status.is_success() {
    return Err(refusal(status, &body));
  }
  let pruned: Pruned = serde_json::from_slice(&body)
    .context("Failed to read Docker's answer")?;
  let any = pruned.caches_deleted.is_some_and(|ids| !ids.is_empty())
    || pruned.space_reclaimed > 0;
  Ok(if any {
    CleanOutcome::Deleted
  } else {
    CleanOutcome::AlreadyGone
  })
}

async fn delete(
  api: &DockerApi,
  path: &str,
) -> anyhow::Result<CleanOutcome> {
  let (status, body) = api
    .send(Method::DELETE, path)
    .await
    .context("Docker didn't confirm it, it may still delete it")?;
  if status == StatusCode::NOT_FOUND {
    Ok(CleanOutcome::AlreadyGone)
  } else if status.is_success() {
    Ok(CleanOutcome::Deleted)
  } else {
    Err(refusal(status, &body))
  }
}

/// Docker's own words for why it refused.
fn refusal(status: StatusCode, body: &[u8]) -> anyhow::Error {
  #[derive(Deserialize)]
  struct Refusal {
    message: String,
  }
  let message = serde_json::from_slice::<Refusal>(body)
    .map(|refusal| refusal.message)
    .unwrap_or_else(|_| {
      format!("{status}: {}", String::from_utf8_lossy(body))
    });
  anyhow!("Docker refused: {message}")
}

#[cfg(test)]
mod tests {
  use std::{
    panic::{AssertUnwindSafe, resume_unwind},
    sync::Mutex,
  };

  use futures_util::FutureExt;
  use serde_json::{Value, json};

  use super::{
    super::fake_docker::{FakeDocker, lock_docker, share_docker},
    *,
  };

  fn item(kind: DiskItemKind, id: &str) -> CleanItem {
    CleanItem {
      kind,
      id: id.to_string(),
      created_at: None,
    }
  }

  async fn outcomes(
    host: &str,
    items: Vec<CleanItem>,
  ) -> Vec<CleanOutcome> {
    clean_host(host, items)
      .await
      .unwrap()
      .results
      .into_iter()
      .map(|result| result.outcome)
      .collect()
  }

  fn in_use(by: &str) -> CleanOutcome {
    CleanOutcome::InUse { by: by.to_string() }
  }

  // Without Docker

  #[tokio::test]
  async fn ids_that_are_not_ids_are_refused() {
    use DiskItemKind::*;
    let docker = FakeDocker::start(|_, _| Some(json!([]))).await;
    let id = "a".repeat(64);
    let mut items = Vec::new();
    for bad in
      ["", "../x", "a?force=true", "..", "a/b", "a%2fb", "a b"]
    {
      for kind in [Container, Image, Volume, CiCache, BuildCache] {
        items.push(item(kind, bad));
      }
    }
    // Names and short ids could mean something else by now.
    items.extend([
      item(Container, "web"),
      item(Container, &id[..12]),
      item(Container, &format!("sha256:{id}")),
      item(Image, "alpine:3.20"),
      item(Image, &format!("sha256:{}", &id[..12])),
      item(Image, &id.to_uppercase()),
      item(Volume, "-v"),
      item(BuildCache, "all"),
    ]);
    let count = items.len();
    let outcomes = outcomes(&docker.host, items).await;
    assert_eq!(outcomes.len(), count);
    for outcome in outcomes {
      assert!(
        matches!(outcome, CleanOutcome::Failed { .. }),
        "{outcome:?}"
      );
    }
    let requests = docker.requests.lock().unwrap().clone();
    assert!(requests.iter().all(|request| request == "GET /info"));
  }

  #[test]
  fn ids_of_a_scan_are_accepted() {
    use DiskItemKind::*;
    let id = "0123456789abcdef".repeat(4);
    for (kind, id) in [
      (Container, id.as_str()),
      (Image, &format!("sha256:{id}")),
      // Podman
      (Image, &id),
      (Volume, "app_db-data.1"),
      (Volume, &id),
      (CiCache, "runner-x-cache-y"),
      (BuildCache, "build-cache"),
    ] {
      assert!(is_id(kind, id), "{kind:?} {id}");
    }
  }

  /// One of each kind, all of them unused as far as `docker` tells.
  fn one_of_each() -> Vec<CleanItem> {
    let volume = |kind, id| CleanItem {
      created_at: Some(1798012800000),
      ..item(kind, id)
    };
    vec![
      item(DiskItemKind::Container, &"c".repeat(64)),
      item(
        DiskItemKind::Image,
        &format!("sha256:{}", "a".repeat(64)),
      ),
      volume(DiskItemKind::Volume, "data"),
      volume(DiskItemKind::CiCache, "runner-x-cache-y"),
    ]
  }

  /// A Docker which has [one_of_each].
  fn has_one_of_each(request: &str) -> (u16, Value) {
    let volume = |name: &str| {
      let time = "2026-12-23T08:00:00Z";
      (200, json!({ "Name": name, "CreatedAt": time }))
    };
    match request {
      "GET /containers/json?all=1" => (
        200,
        json!([{ "Id": "c".repeat(64), "Names": ["/old"],
          "ImageID": "sha256:other", "State": "exited",
          "Mounts": [] }]),
      ),
      "GET /images/json?all=1" => (200, json!([])),
      "GET /volumes/data" => volume("data"),
      "GET /volumes/runner-x-cache-y" => volume("runner-x-cache-y"),
      "GET /info" => (200, json!({})),
      _ if request.starts_with("GET /images/") => (
        200,
        json!({ "Id": format!("sha256:{}", "a".repeat(64)),
          "RepoTags": ["app:1"] }),
      ),
      _ if request.starts_with("DELETE ") => (200, json!([])),
      _ => (404, json!({ "message": "not found" })),
    }
  }

  fn deletions(docker: &FakeDocker) -> Vec<String> {
    let requests = docker.requests.lock().unwrap();
    requests
      .iter()
      .filter(|request| !request.starts_with("GET "))
      .cloned()
      .collect()
  }

  #[tokio::test]
  async fn docker_is_never_told_to_force_or_to_delete_more() {
    let docker = FakeDocker::start_with_status(|request, before| {
      if request.starts_with("GET /images/sha256:") && before > 0 {
        return (404, json!({}));
      }
      has_one_of_each(request)
    })
    .await;
    let outcomes = outcomes(&docker.host, one_of_each()).await;
    assert_eq!(outcomes, vec![CleanOutcome::Deleted; 4]);
    assert_eq!(
      deletions(&docker),
      [
        format!(
          "DELETE /containers/{}?force=false&v=false",
          "c".repeat(64)
        ),
        "DELETE /images/app:1?force=false".to_string(),
        "DELETE /volumes/data?force=false".to_string(),
        "DELETE /volumes/runner-x-cache-y?force=false".to_string(),
      ]
    );
  }

  /// Every way in which a check can fail leaves the item alone.
  #[tokio::test]
  async fn what_cannot_be_checked_is_not_deleted() {
    let list = "GET /containers/json?all=1";
    let unknown_mounts = json!([{ "Id": "db", "ImageID": "x",
      "State": "running", "Mounts": null }]);
    for (what, answer) in [
      (list, (500, json!({ "message": "broken" }))),
      (list, (404, json!({}))),
      (list, (200, json!({}))),
      (list, (200, json!(null))),
      (list, (200, unknown_mounts)),
      ("GET /images/", (500, json!({}))),
      ("GET /images/", (200, json!({ "Id": "sha256:else" }))),
      ("GET /volumes/", (500, json!({}))),
      ("GET /volumes/", (200, json!({ "Name": "data" }))),
    ] {
      let name = format!("{what} {answer:?}");
      let docker =
        FakeDocker::start_with_status(move |request, _| {
          if request.starts_with(what) {
            return answer.clone();
          }
          has_one_of_each(request)
        })
        .await;
      let results = clean_host(&docker.host, one_of_each())
        .await
        .unwrap()
        .results;
      let kinds = match what {
        "GET /images/" => &["images"][..],
        "GET /volumes/" => &["volumes"],
        _ => &["containers", "images", "volumes"],
      };
      let deletions = deletions(&docker);
      for kind in kinds {
        let path = format!("DELETE /{kind}/");
        assert!(
          !deletions.iter().any(|request| request.starts_with(&path)),
          "{name}: {deletions:?}"
        );
      }
      let failed = results
        .iter()
        .filter(|result| {
          matches!(result.outcome, CleanOutcome::Failed { .. })
        })
        .count();
      // There are two volumes.
      let expected = match kinds {
        ["images"] => 1,
        ["volumes"] => 2,
        _ => 4,
      };
      assert_eq!(failed, expected, "{name}: {results:?}");
    }
  }

  /// Podman 3 writes `"Mounts": null` for a database which runs.
  #[tokio::test]
  async fn a_volume_survives_when_the_list_leaves_out_the_mounts() {
    let docker =
      FakeDocker::start_with_status(|request, _| match request {
        "GET /containers/json?all=1" => (
          200,
          json!([{ "Id": "db", "Names": ["db"], "ImageID": "x",
            "State": "running", "Mounts": null }]),
        ),
        "GET /containers/db/json" => (
          200,
          json!({ "State": { "Status": "running" },
            "Mounts": [{ "Type": "volume", "Name": "data" }] }),
        ),
        _ => has_one_of_each(request),
      })
      .await;
    let volume = one_of_each().remove(2);
    let outcomes = outcomes(&docker.host, vec![volume]).await;
    assert_eq!(outcomes, [in_use("db")]);
    assert!(deletions(&docker).is_empty());
  }

  #[tokio::test]
  async fn a_volume_without_a_creation_time_is_not_deleted() {
    let docker = FakeDocker::start_with_status(|request, _| {
      has_one_of_each(request)
    })
    .await;
    let volume = item(DiskItemKind::Volume, "data");
    let outcomes = outcomes(&docker.host, vec![volume]).await;
    assert!(
      matches!(outcomes[..], [CleanOutcome::Failed { .. }]),
      "{outcomes:?}"
    );
    assert!(deletions(&docker).is_empty());
  }

  /// The tags which are gone are reported, as they can't be restored.
  #[tokio::test]
  async fn an_image_used_half_way_names_its_lost_tags() {
    let docker = FakeDocker::start_with_status(|request, before| {
      let id = format!("sha256:{}", "a".repeat(64));
      match (request, before) {
        ("GET /containers/json?all=1", 1..) => (
          200,
          json!([{ "Id": "web", "Names": ["/web"], "ImageID": id,
            "State": "running", "Mounts": [] }]),
        ),
        ("GET /containers/json?all=1", _) => (200, json!([])),
        _ if request.starts_with("GET /images/sha256:") => {
          let tags = &["app:1", "app:2", "app:3"][before.min(2)..];
          (200, json!({ "Id": id, "RepoTags": tags }))
        }
        _ => has_one_of_each(request),
      }
    })
    .await;
    let image = one_of_each().remove(1);
    let outcomes = outcomes(&docker.host, vec![image]).await;
    assert_eq!(
      outcomes,
      [in_use("web (these tags are already removed: app:1)")]
    );
    assert_eq!(
      deletions(&docker),
      ["DELETE /images/app:1?force=false"]
    );
  }

  #[tokio::test]
  async fn a_docker_which_stops_half_way_is_reported_per_item() {
    // Answers the requests for the container and then no more.
    let listener =
      tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("tcp://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
      use tokio::io::{AsyncReadExt, AsyncWriteExt};
      for _ in 0..3 {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 4096];
        let read = stream.read(&mut request).await.unwrap();
        let request = String::from_utf8_lossy(&request[..read]);
        let request =
          request.split(" HTTP").next().unwrap().to_string();
        let (status, body) = has_one_of_each(&request);
        let body = body.to_string();
        let answer = format!(
          "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
          body.len()
        );
        stream.write_all(answer.as_bytes()).await.unwrap();
      }
    });
    let outcomes = outcomes(&host, one_of_each()).await;
    assert_eq!(outcomes[0], CleanOutcome::Deleted);
    assert_eq!(outcomes.len(), 4);
    let errors = outcomes[1..]
      .iter()
      .map(|outcome| match outcome {
        CleanOutcome::Failed { error } => error.as_str(),
        other => panic!("{other:?}"),
      })
      .collect::<Vec<_>>();
    assert!(!errors[0].starts_with("Not tried"), "{errors:?}");
    assert!(errors[1].starts_with("Not tried"), "{errors:?}");
    assert!(errors[2].starts_with("Not tried"), "{errors:?}");
  }

  #[tokio::test]
  async fn a_docker_which_hangs_ends_the_cleanup() {
    let listener =
      tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("tcp://{}", listener.local_addr().unwrap());
    let api = DockerApi::connect(&host)
      .unwrap()
      .with_limit(Duration::from_millis(200));
    let results = clean_with(&api, one_of_each()).await.results;
    assert_eq!(results.len(), 4);
    for result in results {
      assert!(
        matches!(result.outcome, CleanOutcome::Failed { .. }),
        "{result:?}"
      );
    }
    // Only the first request was sent: the rest wasn't tried.
    listener.accept().await.unwrap();
    let another = tokio::time::timeout(
      Duration::from_millis(50),
      listener.accept(),
    );
    assert!(another.await.is_err());
  }

  // With Docker

  /// The throwaway Docker of the tests, and what a test created in it.
  struct TestDocker {
    host: String,
    client: reqwest::Client,
    /// The start of all names of this test.
    name: String,
    /// Paths to delete at the end.
    created: Mutex<Vec<String>>,
  }

  impl TestDocker {
    /// Runs `test` and deletes what it created, also when it fails.
    async fn run(test: impl AsyncFnOnce(&TestDocker)) {
      let _others = share_docker();
      Self::run_locked(test).await
    }

    async fn run_locked(test: impl AsyncFnOnce(&TestDocker)) {
      // No default: that could be a Docker with real data.
      let host = std::env::var("KOMODO_TEST_DOCKER_HOST").expect(
        "KOMODO_TEST_DOCKER_HOST must name a throwaway Docker",
      );
      assert!(
        host.starts_with("tcp://"),
        "The throwaway Docker is at a tcp:// address, not at '{host}'"
      );
      let docker = TestDocker {
        host,
        client: reqwest::Client::builder()
          .no_proxy()
          .tls_certs_only([])
          .build()
          .unwrap(),
        name: format!("km8-{}", uuid::Uuid::new_v4().simple()),
        created: Default::default(),
      };
      let result =
        AssertUnwindSafe(test(&docker)).catch_unwind().await;
      let created =
        std::mem::take(&mut *docker.created.lock().unwrap());
      // Containers were created after what they use.
      for path in created.iter().rev() {
        docker.send(Method::DELETE, path, Vec::new()).await;
      }
      if let Err(panic) = result {
        resume_unwind(panic);
      }
    }

    async fn send(
      &self,
      method: Method,
      path: &str,
      body: Vec<u8>,
    ) -> (StatusCode, String) {
      let base = self.host.replacen("tcp://", "http://", 1);
      let kind = if body.starts_with(b"{") {
        "application/json"
      } else {
        "application/x-tar"
      };
      let response = self
        .client
        .request(method, format!("{base}{path}"))
        .header("Content-Type", kind)
        .body(body)
        .send()
        .await
        .unwrap();
      (response.status(), response.text().await.unwrap())
    }

    async fn post(&self, path: &str, body: Vec<u8>) -> Value {
      let (status, text) = self.send(Method::POST, path, body).await;
      assert!(status.is_success(), "{path}: {status} {text}");
      // An import reports its progress, one object per line.
      let last = text.lines().last().unwrap_or("null");
      serde_json::from_str(last).unwrap_or_default()
    }

    async fn exists(&self, path: &str) -> bool {
      let (status, text) =
        self.send(Method::GET, path, Vec::new()).await;
      assert!(
        status.is_success() || status == StatusCode::NOT_FOUND,
        "{path}: {status} {text}"
      );
      status.is_success()
    }

    async fn get(&self, path: &str) -> Value {
      let (status, text) =
        self.send(Method::GET, path, Vec::new()).await;
      assert!(status.is_success(), "{path}: {status} {text}");
      serde_json::from_str(&text).unwrap()
    }

    fn delete_later(&self, path: String) {
      self.created.lock().unwrap().push(path);
    }

    /// An image of its own with one program, which waits forever.
    /// Returns its id. Its tag is `<name>:1`.
    async fn image(&self) -> String {
      let path =
        format!("/images/create?fromSrc=-&repo={}&tag=1", self.name);
      self.post(&path, tar("pause", &wait_forever())).await;
      self.delete_later(format!("/images/{}:1", self.name));
      let path = format!("/images/{}:1/json", self.name);
      let image = self.get(&path).await;
      image["Id"].as_str().unwrap().to_string()
    }

    async fn tag(&self, image: &str, tag: &str) {
      let path =
        format!("/images/{image}/tag?repo={}&tag={tag}", self.name);
      self.post(&path, Vec::new()).await;
      self.delete_later(format!("/images/{}:{tag}", self.name));
    }

    async fn tags(&self, image: &str) -> Vec<String> {
      let image = self.get(&format!("/images/{image}/json")).await;
      let mut tags: Vec<String> =
        serde_json::from_value(image["RepoTags"].clone()).unwrap();
      tags.sort();
      tags
    }

    /// Creates a container `<name>-<suffix>` and returns its id.
    async fn container(
      &self,
      suffix: &str,
      image: &str,
      host_config: Value,
    ) -> String {
      let config = json!({
        "Image": image, "Cmd": ["/pause"],
        "Volumes": { "/anonymous": {} },
        "HostConfig": host_config,
      });
      let path =
        format!("/containers/create?name={}-{suffix}", self.name);
      let created = self.post(&path, config.to_string().into()).await;
      let id = created["Id"].as_str().unwrap().to_string();
      let container =
        self.get(&format!("/containers/{id}/json")).await;
      for mount in container["Mounts"].as_array().unwrap() {
        if mount["Destination"] == "/anonymous" {
          let name = mount["Name"].as_str().unwrap();
          self.delete_later(format!("/volumes/{name}"));
        }
      }
      self.delete_later(format!("/containers/{id}?force=true"));
      id
    }

    async fn start(&self, container: &str) {
      let path = format!("/containers/{container}/start");
      self.post(&path, Vec::new()).await;
    }

    async fn kill(&self, container: &str) {
      let path = format!("/containers/{container}/kill");
      self.post(&path, Vec::new()).await;
      let path = format!("/containers/{container}/wait");
      self.post(&path, Vec::new()).await;
    }

    /// Creates a volume `<name>-<suffix>` and returns the item which
    /// a scan would list for it.
    async fn volume(&self, suffix: &str) -> CleanItem {
      let name = format!("{}-{suffix}", self.name);
      let body = json!({ "Name": name }).to_string().into();
      let volume = self.post("/volumes/create", body).await;
      self.delete_later(format!("/volumes/{name}"));
      CleanItem {
        created_at: unix_ms(volume["CreatedAt"].as_str().unwrap()),
        ..item(DiskItemKind::Volume, &name)
      }
    }

    async fn clean(
      &self,
      items: Vec<CleanItem>,
    ) -> Vec<CleanOutcome> {
      outcomes(&self.host, items).await
    }
  }

  /// A tar archive with one executable file.
  fn tar(name: &str, content: &[u8]) -> Vec<u8> {
    let mut header = [0; 512];
    let mut put = |at: usize, text: &str| {
      header[at..at + text.len()].copy_from_slice(text.as_bytes());
    };
    put(0, name);
    put(100, "0000755");
    put(108, "0000000");
    put(116, "0000000");
    put(124, &format!("{:011o}", content.len()));
    put(136, "00000000000");
    put(148, "        ");
    put(156, "0");
    put(257, "ustar");
    put(263, "00");
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[148..156]
      .copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut tar = header.to_vec();
    tar.extend(content);
    // Padding, and two empty blocks at the end.
    tar.resize(tar.len().next_multiple_of(512) + 1024, 0);
    tar
  }

  /// The smallest x86-64 Linux program which waits for a signal. With
  /// it the tests need no image from the internet.
  fn wait_forever() -> Vec<u8> {
    let code = [
      0xb8, 34, 0, 0, 0, // mov eax, pause
      0x0f, 0x05, // syscall
      0xeb, 0xf7, // again
    ];
    let start: u64 = 0x400000;
    let size = 64 + 56 + code.len() as u64;
    let mut elf = b"\x7fELF\x02\x01\x01".to_vec();
    elf.resize(16, 0);
    elf.extend([2, 0, 62, 0, 1, 0, 0, 0]);
    // Entry point, program headers, section headers.
    for value in [start + 64 + 56, 64, 0] {
      elf.extend(value.to_le_bytes());
    }
    elf.extend([0; 4]);
    for value in [64u16, 56, 1, 0, 0, 0] {
      elf.extend(value.to_le_bytes());
    }
    // One segment: all of the file, readable and executable.
    elf.extend([1, 0, 0, 0, 5, 0, 0, 0]);
    for value in [0, start, start, size, size, 0x1000] {
      elf.extend(value.to_le_bytes());
    }
    elf.extend(code);
    elf
  }

  use DiskItemKind::{BuildCache, CiCache, Container, Image};

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn a_container_started_after_the_scan_survives() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let id = docker.container("web", &image, json!({})).await;
      docker.start(&id).await;
      let outcomes = docker.clean(vec![item(Container, &id)]).await;
      assert_eq!(outcomes, [in_use(&format!("{}-web", docker.name))]);
      let container =
        docker.get(&format!("/containers/{id}/json")).await;
      assert_eq!(container["State"]["Status"], "running");
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn an_image_with_two_tags_in_use_keeps_both_tags() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      docker.tag(&image, "2").await;
      let tag = format!("{}:1", docker.name);
      let id = docker.container("web", &tag, json!({})).await;
      docker.start(&id).await;
      let both =
        [format!("{}:1", docker.name), format!("{}:2", docker.name)];
      let used = in_use(&format!("{}-web", docker.name));
      let outcomes = docker.clean(vec![item(Image, &image)]).await;
      assert_eq!(outcomes, [used.clone()]);
      assert_eq!(docker.tags(&image).await, both);
      // Neither does it lose one to a stopped container.
      docker.kill(&id).await;
      let outcomes = docker.clean(vec![item(Image, &image)]).await;
      assert_eq!(outcomes, [used]);
      assert_eq!(docker.tags(&image).await, both);
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn an_image_goes_with_all_its_tags() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      docker.tag(&image, "2").await;
      docker.tag(&image, "3").await;
      let outcomes = docker.clean(vec![item(Image, &image)]).await;
      assert_eq!(outcomes, [CleanOutcome::Deleted]);
      for name in [
        image,
        format!("{}:1", docker.name),
        format!("{}:3", docker.name),
      ] {
        let path = format!("/images/{name}/json");
        assert!(!docker.exists(&path).await, "{name}");
      }
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn an_image_goes_after_the_ones_built_on_it() {
    TestDocker::run(async |docker| {
      let base = docker.image().await;
      docker.tag(&base, "2").await;
      let container =
        docker.container("build", &base, json!({})).await;
      let path = format!(
        "/commit?container={container}&repo={}&tag=child",
        docker.name
      );
      let child = docker.post(&path, b"{}".to_vec()).await;
      let child = child["Id"].as_str().unwrap().to_string();
      docker.delete_later(format!("/images/{}:child", docker.name));
      let outcomes =
        docker.clean(vec![item(Container, &container)]).await;
      assert_eq!(outcomes, [CleanOutcome::Deleted]);

      // The base alone keeps its tags if Docker would keep it.
      let outcomes = docker.clean(vec![item(Image, &base)]).await;
      println!("the base alone: {outcomes:?}");
      let path = format!("/images/{base}/json");
      if outcomes == [CleanOutcome::Deleted] {
        assert!(!docker.exists(&path).await);
        assert!(
          docker.exists(&format!("/images/{child}/json")).await
        );
        return;
      }
      assert!(matches!(outcomes[..], [CleanOutcome::Failed { .. }]));
      assert_eq!(docker.tags(&base).await.len(), 2);

      let image = |id: &str, created_at| CleanItem {
        created_at: Some(created_at),
        ..item(Image, id)
      };
      let outcomes = docker
        .clean(vec![image(&base, 1000), image(&child, 2000)])
        .await;
      assert_eq!(outcomes, vec![CleanOutcome::Deleted; 2]);
      assert!(!docker.exists(&path).await);
    })
    .await;
  }

  /// Docker 29 deletes a mounted image when asked by its id, and the
  /// only trace of the mount is a tag which another image has now.
  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn an_image_mounted_under_a_moved_tag_survives() {
    // Meanwhile no image can be deleted there.
    let _alone = lock_docker();
    TestDocker::run_locked(async |docker| {
      let version = docker.get("/version").await;
      let version = version["Version"].as_str().unwrap().to_string();
      let major: u32 =
        version.split('.').next().unwrap().parse().unwrap();
      if major < 29 {
        println!("skipped: Docker {version} can't mount images");
        return;
      }
      let mounted = docker.image().await;
      docker.tag(&mounted, "model").await;
      // The container's own image is another one.
      let path = format!(
        "/images/create?fromSrc=-&repo={}&tag=own",
        docker.name
      );
      docker.post(&path, tar("pause", &wait_forever())).await;
      let tag = |tag: &str| format!("{}:{tag}", docker.name);
      docker.delete_later(format!("/images/{}", tag("own")));
      let id = docker
        .container(
          "web",
          &tag("own"),
          json!({ "Mounts": [{ "Type": "image",
            "Source": tag("model"), "Target": "/model" }] }),
        )
        .await;
      docker.start(&id).await;
      let used = in_use(&format!("{}-web", docker.name));
      let outcomes = docker.clean(vec![item(Image, &mounted)]).await;
      assert_eq!(outcomes, [used.clone()]);

      docker.tag(&tag("own"), "model").await;
      let outcomes = docker.clean(vec![item(Image, &mounted)]).await;
      assert_eq!(outcomes, [used.clone()]);
      assert_eq!(docker.tags(&mounted).await, [tag("1")]);
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn a_volume_recreated_under_the_same_name_survives() {
    TestDocker::run(async |docker| {
      let old = docker.volume("data").await;
      let path = format!("/volumes/{}", old.id);
      docker.send(Method::DELETE, &path, Vec::new()).await;
      assert!(!docker.exists(&path).await);
      // Docker writes the time in whole seconds.
      tokio::time::sleep(Duration::from_millis(1100)).await;
      let new = docker.volume("data").await;
      let outcomes = docker.clean(vec![old]).await;
      assert_eq!(outcomes, [CleanOutcome::Changed]);
      assert!(docker.exists(&path).await);
      let outcomes = docker.clean(vec![new]).await;
      assert_eq!(outcomes, [CleanOutcome::Deleted]);
      assert!(!docker.exists(&path).await);
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn a_volume_attached_to_a_stopped_container_survives() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let volume = docker.volume("data").await;
      let binds =
        json!({ "Binds": [format!("{}:/data", volume.id)] });
      let id = docker.container("db", &image, binds).await;
      docker.start(&id).await;
      docker.kill(&id).await;
      let path = format!("/volumes/{}", volume.id);
      let outcomes = docker.clean(vec![volume]).await;
      assert_eq!(outcomes, [in_use(&format!("{}-db", docker.name))]);
      assert!(docker.exists(&path).await);
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn containers_go_before_the_images_they_block() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let container =
        docker.container("old", &image, json!({})).await;
      let response = clean_host(
        &docker.host,
        vec![item(Image, &image), item(Container, &container)],
      )
      .await
      .unwrap();
      let results = response
        .results
        .into_iter()
        .map(|result| (result.kind, result.id, result.outcome))
        .collect::<Vec<_>>();
      assert_eq!(
        results,
        [
          (Container, container, CleanOutcome::Deleted),
          (Image, image.clone(), CleanOutcome::Deleted),
        ]
      );
      assert!(!docker.exists(&format!("/images/{image}/json")).await);
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn deleting_a_container_keeps_its_volumes() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let volume = docker.volume("data").await;
      let binds =
        json!({ "Binds": [format!("{}:/data", volume.id)] });
      let id = docker.container("db", &image, binds).await;
      let path = format!("/containers/{id}/json");
      let container = docker.get(&path).await;
      let volumes = container["Mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|mount| mount["Name"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
      // One with a name and one without.
      assert_eq!(volumes.len(), 2);
      let outcomes = docker.clean(vec![item(Container, &id)]).await;
      assert_eq!(outcomes, [CleanOutcome::Deleted]);
      assert!(!docker.exists(&path).await);
      for volume in volumes {
        assert!(docker.exists(&format!("/volumes/{volume}")).await);
      }
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn one_refusal_does_not_stop_the_rest() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let used = docker.volume("used").await;
      let free = docker.volume("free").await;
      let binds = json!({ "Binds": [format!("{}:/data", used.id)] });
      let running = docker.container("web", &image, binds).await;
      docker.start(&running).await;
      let stopped = docker.container("old", &image, json!({})).await;
      let outcomes = docker
        .clean(vec![
          item(Container, &running),
          item(Container, "not an id"),
          item(Container, &stopped),
          item(Image, &image),
          CleanItem {
            created_at: Some(1),
            ..used.clone()
          },
          free.clone(),
        ])
        .await;
      let web = in_use(&format!("{}-web", docker.name));
      assert_eq!(outcomes[0], web);
      assert!(matches!(outcomes[1], CleanOutcome::Failed { .. }));
      assert_eq!(outcomes[2], CleanOutcome::Deleted);
      assert_eq!(outcomes[3], web);
      // The newest first.
      assert_eq!(outcomes[4], CleanOutcome::Deleted);
      assert_eq!(outcomes[5], web);
      for (path, there) in [
        (format!("/containers/{running}/json"), true),
        (format!("/containers/{stopped}/json"), false),
        (format!("/images/{image}/json"), true),
        (format!("/volumes/{}", used.id), true),
        (format!("/volumes/{}", free.id), false),
      ] {
        assert_eq!(docker.exists(&path).await, there, "{path}");
      }
    })
    .await;
  }

  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn something_already_deleted_is_already_gone() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let volume = docker.volume("data").await;
      let container =
        docker.container("old", &image, json!({})).await;
      let items = vec![
        item(Container, &container),
        item(Image, &image),
        volume.clone(),
        CleanItem {
          kind: CiCache,
          id: format!("{}-never", docker.name),
          created_at: Some(1),
        },
      ];
      let outcomes = docker.clean(items.clone()).await;
      assert_eq!(outcomes[..3], vec![CleanOutcome::Deleted; 3]);
      assert_eq!(outcomes[3], CleanOutcome::AlreadyGone);
      let outcomes = docker.clean(items).await;
      assert_eq!(outcomes, vec![CleanOutcome::AlreadyGone; 4]);
    })
    .await;
  }

  /// Clears the build cache of the throwaway Docker: no other test
  /// may rely on it.
  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn the_build_cache_goes() {
    TestDocker::run(async |docker| {
      let dockerfile = b"FROM scratch\nCOPY Dockerfile /\n";
      let path = format!("/build?version=2&t={}:built", docker.name);
      docker.post(&path, tar("Dockerfile", dockerfile)).await;
      docker.delete_later(format!("/images/{}:built", docker.name));
      let entries = async || {
        let usage = docker.get("/system/df?type=build-cache").await;
        usage["BuildCache"].as_array().unwrap().len()
      };
      assert!(entries().await > 0);
      let cache = || vec![item(BuildCache, BUILD_CACHE_ID)];
      let outcomes = docker.clean(cache()).await;
      assert_eq!(outcomes, [CleanOutcome::Deleted]);
      assert_eq!(entries().await, 0);
      let outcomes = docker.clean(cache()).await;
      assert_eq!(outcomes, [CleanOutcome::AlreadyGone]);
      let image = format!("/images/{}:built/json", docker.name);
      assert!(docker.exists(&image).await);
    })
    .await;
  }
}
