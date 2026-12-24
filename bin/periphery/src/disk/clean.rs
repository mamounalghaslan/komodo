//! Deletes unused Docker data by id.
//!
//! The items come from a scan which may be days old, so each is
//! checked again right before it is deleted, by the rules of the scan.
//! Whatever can't be checked is not deleted. Docker is never told to
//! force anything: what it refuses stays.

use std::{cmp::Reverse, collections::BTreeSet, time::Duration};

use anyhow::{Context, anyhow};
use komodo_client::entities::disk_scan::DiskItemKind;
use periphery_client::api::disk::{
  CleanDiskResponse, CleanItem, CleanOutcome, CleanResult,
};
use reqwest::{Method, StatusCode};
use serde::Deserialize;

use super::{
  DockerApi, DockerInfo, RUNNING,
  classify::{
    BUILD_CACHE_ID, image_users, is_in_use, may_start_soon,
    volume_users,
  },
  current_docker_disk, docker_host, is_image_reference, run_alone,
  usage::{RawVolume, bare_id, parse_build_cache, unix_ms},
};

/// Deleting a big image or the build cache can take minutes. This
/// only ends a request which hangs.
const ANSWER_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How often an image is checked again because its tags changed during
/// the check.
const RESTARTS: usize = 5;
/// Added when Docker didn't answer to a deletion.
const NOT_CONFIRMED: &str =
  "Docker didn't confirm it, it may still delete it";

/// Deletes from the Docker which the agent monitors.
pub async fn clean(
  items: Vec<CleanItem>,
) -> anyhow::Result<CleanDiskResponse> {
  let _alone = run_alone(&RUNNING)?;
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
    let mut removed_tags = Vec::new();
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
      delete_if_unused(api, &item, &mut removed_tags)
        .await
        .unwrap_or_else(|error| {
          let text = format!("{error:#}");
          if is_no_answer(&error) {
            stopped = Some(text.clone());
          }
          CleanOutcome::Failed { error: text }
        })
    };
    if outcome == CleanOutcome::Deleted {
      removed_tags.clear();
    }
    tracing::info!(
      "Disk cleanup | {:?} {} | {outcome:?} | tags removed: {removed_tags:?}",
      item.kind,
      item.id
    );
    results.push(CleanResult {
      kind: item.kind,
      id: item.id,
      outcome,
      removed_tags,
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

/// `removed_tags` gets the tags an image lost, whatever happens to
/// the image then.
async fn delete_if_unused(
  api: &DockerApi,
  item: &CleanItem,
  removed_tags: &mut Vec<String>,
) -> anyhow::Result<CleanOutcome> {
  match item.kind {
    DiskItemKind::Container => clean_container(api, &item.id).await,
    DiskItemKind::Image => {
      match clean_image(api, item, removed_tags).await? {
        // It was there when its first tag was removed.
        CleanOutcome::AlreadyGone if !removed_tags.is_empty() => {
          Ok(CleanOutcome::Deleted)
        }
        outcome => Ok(outcome),
      }
    }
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
  if may_start_soon(container) {
    return Err(anyhow!(
      "It was created less than an hour ago (or Docker doesn't tell when), so it may be about to start"
    ));
  }
  if is_in_use(container) {
    return Ok(CleanOutcome::InUse {
      by: container.name.clone(),
    });
  }
  // `v` would delete its volumes without a name too.
  let path = format!("/containers/{id}?force=false&v=false");
  Ok(deleted_or_gone(delete(api, &path).await?))
}

/// Removes the tags one by one, and with the last one the image.
///
/// Docker itself only protects the last tag of an image in use, so all
/// is checked again before each. It also can't be asked to remove a
/// tag only from this image: the tag may move to another one, which a
/// build or a pull does. So that is what is checked last.
async fn clean_image(
  api: &DockerApi,
  item: &CleanItem,
  removed_tags: &mut Vec<String>,
) -> anyhow::Result<CleanOutcome> {
  let id = item.id.as_str();
  let mut restarts = 0;
  while restarts <= RESTARTS {
    let Some(image) = find_image(api, id).await? else {
      return Ok(CleanOutcome::AlreadyGone);
    };
    if bare_id(&image.id) != bare_id(id) {
      return Err(anyhow!("Docker answered with image {}", image.id));
    }
    let names = image.names();
    // Someone gave it a tag since the scan, gave one back, or pulled
    // it by its digest, eg. for a Compose file which names that.
    if names.iter().any(|name| {
      removed_tags.contains(name) || !was_scanned(item, &image, name)
    }) || has_new_digest(item, &image)
    {
      return Ok(CleanOutcome::Changed);
    }
    if removed_tags.is_empty() && !names.is_empty() {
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
    let containers = api.containers(false).await?;
    // With the removed tags: an untagged image counts as used more
    // easily, which this must not cause half way.
    let tags = [names.as_slice(), removed_tags.as_slice()].concat();
    // Stopped ones too: Docker keeps the image for them.
    if let Some(user) = image_users(id, &tags, &containers).next() {
      return Ok(CleanOutcome::InUse {
        by: user.name.clone(),
      });
    }
    let name = names.first().map_or(id, String::as_str);
    if !is_image_reference(name) {
      return Err(anyhow!("Can't remove its tag '{name}'"));
    }
    if !find_image(api, name).await?.is_some_and(|now| {
      bare_id(&now.id) == bare_id(id) && now.names() == names
    }) {
      restarts += 1;
      continue;
    }

    // Without `noprune`, untagged images it was built on go too.
    let path = format!("/images/{name}?force=false&noprune=true");
    let Some(answer) = delete(api, &path).await? else {
      restarts += 1;
      continue;
    };
    if name != id {
      removed_tags.push(name.to_string());
    }
    let answer: Option<Vec<RemovedImage>> =
      serde_json::from_slice(&answer)
        .context("Failed to read Docker's answer")?;
    let deleted = answer
      .into_iter()
      .flatten()
      .filter_map(|removed| removed.deleted)
      .collect::<Vec<_>>();
    if deleted
      .iter()
      .any(|deleted| bare_id(deleted) == bare_id(id))
    {
      return Ok(CleanOutcome::Deleted);
    }
    if let Some(other) = deleted.first() {
      return Err(anyhow!(
        "Docker deleted image {other} instead: '{name}' moved to it at that moment"
      ));
    }
    if names.len() <= 1 {
      return Err(anyhow!(
        "Docker removed '{name}' but deleted no image: the image got a tag, or the tag moved to another image, at that moment"
      ));
    }
  }
  Err(anyhow!("Its tags keep changing"))
}

/// Whether the image had this one of its names when it was scanned.
fn was_scanned(
  item: &CleanItem,
  image: &TaggedImage,
  name: &String,
) -> bool {
  // Docker 29 lists a digest it was pulled by among the tags, in the
  // scan too.
  if image.repo_tags.iter().flatten().any(|tag| tag == name) {
    return item.tags.contains(name);
  }
  item
    .digests
    .as_ref()
    .is_none_or(|digests| digests.contains(name))
}

/// Whether the image got a digest since it was scanned, also one of a
/// repository of which it has a tag. Docker 24 tells no more about a
/// pull by digest. It answers the same after a push, so the image is
/// kept then too.
fn has_new_digest(item: &CleanItem, image: &TaggedImage) -> bool {
  // With containerd's image store such a pull is among the tags, and
  // the list of images, which the scan reads, has the digest of only
  // one of the repositories.
  if image.descriptor.is_some() {
    return false;
  }
  item.digests.as_ref().is_some_and(|scanned| {
    image
      .repo_digests
      .iter()
      .flatten()
      .filter(|digest| !digest.contains("<none>"))
      .any(|digest| !scanned.contains(digest))
  })
}

/// By an id or a name.
async fn find_image(
  api: &DockerApi,
  name: &str,
) -> anyhow::Result<Option<TaggedImage>> {
  api.find(&format!("/images/{name}/json")).await
}

/// One line of Docker's answer to a deletion. It names the images it
/// deleted, and in older versions their layers.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RemovedImage {
  #[serde(default)]
  deleted: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TaggedImage {
  id: String,
  #[serde(default)]
  repo_tags: Option<Vec<String>>,
  #[serde(default)]
  repo_digests: Option<Vec<String>>,
  /// Only there when containerd stores the images.
  #[serde(default)]
  descriptor: Option<serde::de::IgnoredAny>,
}

impl TaggedImage {
  /// All names Docker keeps the image by: its tags, and the digests
  /// it was pulled by without a tag. The digest of a repository with
  /// a tag goes with that tag. In a fixed order.
  fn names(&self) -> Vec<String> {
    let named = |listed: &Option<Vec<String>>| {
      listed
        .iter()
        .flatten()
        // How Docker writes "none" in places.
        .filter(|name| !name.contains("<none>"))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    };
    let mut names = named(&self.repo_tags);
    let digests = named(&self.repo_digests)
      .into_iter()
      .filter(|digest| {
        let repository = digest.split('@').next();
        !names.iter().any(|tag| {
          tag == digest
            || tag.rsplit_once(':').map(|(name, _)| name)
              == repository
        })
      })
      .collect::<Vec<_>>();
    names.extend(digests);
    names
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
  let containers = api.containers(false).await?;
  if let Some(user) = volume_users(name, &containers).next() {
    return Ok(CleanOutcome::InUse {
      by: user.name.clone(),
    });
  }
  // Last, as Docker checks again for containers, but not for this.
  let path = format!("/volumes/{name}");
  let Some(volume) = api.find::<RawVolume>(&path).await? else {
    return Ok(CleanOutcome::AlreadyGone);
  };
  let now = unix_ms(&volume.created_at)
    .context("Docker doesn't tell when it was created")?;
  if volume.name != name || now != created_at {
    return Ok(CleanOutcome::Changed);
  }
  let deleted = delete(api, &format!("{path}?force=false")).await?;
  Ok(deleted_or_gone(deleted))
}

/// Docker keeps what a running build uses.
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
  let (status, body) = api
    .send(Method::POST, "/build/prune?all=true")
    .await
    .context(NOT_CONFIRMED)?;
  if !status.is_success() {
    return Err(refusal(status, &body));
  }
  let pruned: Pruned = serde_json::from_slice(&body)
    .context("Failed to read Docker's answer")?;
  let any = pruned.caches_deleted.is_some_and(|ids| !ids.is_empty())
    || pruned.space_reclaimed > 0;
  if any {
    return Ok(CleanOutcome::Deleted);
  }
  let path = "/system/df?type=build-cache&verbose=1";
  let kept = parse_build_cache(&api.get_bytes(path).await?)?;
  if kept.is_empty() {
    Ok(CleanOutcome::AlreadyGone)
  } else if kept.iter().any(|entry| entry.in_use) {
    Err(anyhow!("a running build uses it"))
  } else {
    Err(anyhow!("Docker kept it and doesn't tell why"))
  }
}

fn deleted_or_gone(answer: Option<Vec<u8>>) -> CleanOutcome {
  match answer {
    Some(_) => CleanOutcome::Deleted,
    None => CleanOutcome::AlreadyGone,
  }
}

/// Docker's answer to a deletion. None when it doesn't have the
/// object.
async fn delete(
  api: &DockerApi,
  path: &str,
) -> anyhow::Result<Option<Vec<u8>>> {
  let (status, body) = api
    .send(Method::DELETE, path)
    .await
    .context(NOT_CONFIRMED)?;
  if status == StatusCode::NOT_FOUND {
    Ok(None)
  } else if status.is_success() {
    Ok(Some(body))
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
      tags: Vec::new(),
      digests: None,
    }
  }

  /// The item of an image which had `tags` when it was scanned.
  fn image_item(id: &str, tags: &[&str]) -> CleanItem {
    CleanItem {
      tags: tags.iter().map(|tag| tag.to_string()).collect(),
      ..item(DiskItemKind::Image, id)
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

  fn app() -> String {
    format!("sha256:{}", "a".repeat(64))
  }

  /// One of each kind, all of them unused as far as `docker` tells.
  fn one_of_each() -> Vec<CleanItem> {
    let volume = |kind, id| CleanItem {
      created_at: Some(1798012800000),
      ..item(kind, id)
    };
    vec![
      item(DiskItemKind::Container, &"c".repeat(64)),
      image_item(&app(), &["app:1"]),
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
      _ if request.starts_with("DELETE /images/") => {
        (200, json!([{ "Untagged": "app:1" }, { "Deleted": app() }]))
      }
      _ if request.starts_with("DELETE ") => (200, json!(null)),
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
    let docker = FakeDocker::start_with_status(|request, _| {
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
        "DELETE /images/app:1?force=false&noprune=true".to_string(),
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

  /// The one result for the image of [one_of_each], which was scanned
  /// with `tags`, and the deletions sent.
  async fn clean_app(
    tags: &[&str],
    answer: impl Fn(&str, usize) -> (u16, Value)
    + Clone
    + Send
    + Sync
    + 'static,
  ) -> (CleanResult, Vec<String>) {
    let docker = FakeDocker::start_with_status(answer).await;
    let response =
      clean_host(&docker.host, vec![image_item(&app(), tags)])
        .await
        .unwrap();
    let result = response.results.into_iter().next().unwrap();
    (result, deletions(&docker))
  }

  fn failed(result: &CleanResult) -> &str {
    match &result.outcome {
      CleanOutcome::Failed { error } => error,
      other => panic!("{other:?}"),
    }
  }

  fn remove(name: &str) -> String {
    format!("DELETE /images/{name}?force=false&noprune=true")
  }

  /// The tags which are gone are reported, as they can't be restored.
  #[tokio::test]
  async fn an_image_used_half_way_names_its_lost_tags() {
    let tags = ["app:1", "app:2", "app:3"];
    let (result, deletions) =
      clean_app(&tags, move |request, before| {
        match (request, before) {
          ("GET /containers/json?all=1", 1..) => (
            200,
            json!([{ "Id": "web", "Names": ["/web"],
              "ImageID": app(), "State": "running",
              "Mounts": [] }]),
          ),
          ("GET /containers/json?all=1", _) => (200, json!([])),
          _ if request.starts_with("GET /images/sha256:") => (
            200,
            json!({ "Id": app(), "RepoTags": tags[before.min(1)..] }),
          ),
          ("GET /images/app:1/json", _) => {
            (200, json!({ "Id": app(), "RepoTags": tags }))
          }
          ("DELETE /images/app:1?force=false&noprune=true", _) => {
            (200, json!([{ "Untagged": "app:1" }]))
          }
          _ => has_one_of_each(request),
        }
      })
      .await;
    assert_eq!(result.outcome, in_use("web"));
    assert_eq!(result.removed_tags, ["app:1"]);
    assert_eq!(deletions, [remove("app:1")]);
  }

  /// A build which finishes during the check takes over the tag.
  #[tokio::test]
  async fn a_tag_which_moves_during_the_check_is_left_alone() {
    let new = || format!("sha256:{}", "b".repeat(64));
    let (result, deletions) =
      clean_app(&["app:1"], move |request, before| {
        match (request, before) {
          ("GET /images/app:1/json", _) => {
            (200, json!({ "Id": new(), "RepoTags": ["app:1"] }))
          }
          // Read before the build finished, then after.
          _ if request.starts_with("GET /images/sha256:")
            && before > 0 =>
          {
            (200, json!({ "Id": app(), "RepoTags": [] }))
          }
          _ => has_one_of_each(request),
        }
      })
      .await;
    assert_eq!(result.outcome, CleanOutcome::Deleted);
    assert_eq!(deletions, [remove(&app())]);

    // One which never settles is given up.
    let (result, deletions) =
      clean_app(&["app:1"], move |request, _| {
        if request == "GET /images/app:1/json" {
          return (200, json!({ "Id": new() }));
        }
        has_one_of_each(request)
      })
      .await;
    assert_eq!(failed(&result), "Its tags keep changing");
    assert!(deletions.is_empty());
  }

  /// What is left of the race above: Docker's answer tells.
  #[tokio::test]
  async fn deleting_another_image_is_never_a_success() {
    let other = format!("sha256:{}", "b".repeat(64));
    for (answer, says) in [
      (
        json!([{ "Untagged": "app:1" }, { "Deleted": other }]),
        other.as_str(),
      ),
      (json!([{ "Untagged": "app:1" }]), "deleted no image"),
      (json!([]), "deleted no image"),
      (json!(null), "deleted no image"),
      (json!("done"), "Failed to read"),
    ] {
      let (result, deletions) =
        clean_app(&["app:1"], move |request, _| {
          if request.starts_with("DELETE ") {
            return (200, answer.clone());
          }
          has_one_of_each(request)
        })
        .await;
      assert!(failed(&result).contains(says), "{result:?}");
      assert_eq!(result.removed_tags, ["app:1"]);
      assert_eq!(deletions, [remove("app:1")]);
    }
  }

  #[tokio::test]
  async fn an_image_with_a_new_tag_is_left_alone() {
    let clean = async |scanned: &[&str], tags: Value| {
      let (result, deletions) =
        clean_app(scanned, move |request, _| {
          if request.starts_with("GET /images/")
            && request.ends_with("/json")
          {
            return (200, json!({ "Id": app(), "RepoTags": tags }));
          }
          has_one_of_each(request)
        })
        .await;
      (result.outcome, deletions.len())
    };
    let changed = (CleanOutcome::Changed, 0);
    let deleted = (CleanOutcome::Deleted, 1);
    let both = json!(["app:1", "app:keep"]);
    assert_eq!(clean(&["app:1"], both).await, changed);
    // An older Core doesn't send the tags.
    assert_eq!(clean(&[], json!(["app:1"])).await, changed);
    // One which is gone since is fine.
    let one = json!(["app:1"]);
    assert_eq!(clean(&["app:1", "app:2"], one).await, deleted);
    assert_eq!(clean(&["app:1"], json!([])).await, deleted);
    assert_eq!(clean(&[], json!(["<none>:<none>"])).await, deleted);
  }

  /// Eg. for a Compose file which names the image by its digest. The
  /// answers are those of Docker 24, which lists the digest apart from
  /// the tags, and of Docker 29, where it is one of the tags.
  #[tokio::test]
  async fn an_image_pulled_by_its_digest_since_the_scan_stays() {
    const DIGEST: &str = "registry.example.com/app@sha256:1dc8";
    const OWN: &str = "app@sha256:1dc8";
    let clean =
      async |tags: &[&str], digests: Option<&[&str]>, now: Value| {
        let docker =
          FakeDocker::start_with_status(move |request, _| {
            if request.starts_with("GET /images/")
              && request.ends_with("/json")
            {
              return (200, now.clone());
            }
            if request.starts_with("DELETE ") {
              return (200, json!([{ "Deleted": app() }]));
            }
            has_one_of_each(request)
          })
          .await;
        let item = CleanItem {
          digests: digests.map(|digests| {
            digests.iter().map(ToString::to_string).collect()
          }),
          ..image_item(&app(), tags)
        };
        let outcome =
          outcomes(&docker.host, vec![item]).await.remove(0);
        (outcome, deletions(&docker).len())
      };
    let changed = (CleanOutcome::Changed, 0);
    let deleted = (CleanOutcome::Deleted, 1);

    let old = |digests: &[&str]| {
      json!({ "Id": app(), "RepoTags": ["app:1"],
        "RepoDigests": digests })
    };
    for digest in [DIGEST, OWN] {
      let now = || old(&[digest]);
      assert_eq!(
        clean(&["app:1"], Some(&[]), now()).await,
        changed,
        "{digest}"
      );
      assert_eq!(
        clean(&["app:1"], Some(&[digest]), now()).await,
        deleted,
        "{digest}"
      );
      // A scan which doesn't tell the digests.
      assert_eq!(
        clean(&["app:1"], None, now()).await,
        deleted,
        "{digest}"
      );
    }

    let new = |tags: &[&str], digests: &[&str]| {
      json!({ "Id": app(), "RepoTags": tags,
        "RepoDigests": digests, "Descriptor": {} })
    };
    // It lists the digest of only one of the repositories.
    let two = ["app:1", "registry.example.com/app:1"];
    assert_eq!(
      clean(&two, Some(&[DIGEST]), new(&two, &[OWN, DIGEST]))
        .await
        .0,
      CleanOutcome::Deleted
    );
    for (name, digests) in
      [(DIGEST, vec![OWN, DIGEST]), (OWN, vec![OWN])]
    {
      let new = || new(&["app:1", name], &digests);
      assert_eq!(
        clean(&["app:1"], Some(&[OWN]), new()).await,
        changed,
        "{name}"
      );
      assert_eq!(
        clean(&["app:1", name], Some(&[OWN]), new()).await,
        deleted,
        "{name}"
      );
    }
  }

  /// Compose creates all containers first, and starts one when those
  /// it depends on are healthy.
  #[tokio::test]
  async fn a_container_created_just_now_is_not_deleted() {
    let now = komodo_client::entities::komodo_timestamp() / 1000;
    let clean = async |state: &'static str, created: Value| {
      let id = "c".repeat(64);
      let container = item(DiskItemKind::Container, &id);
      let docker =
        FakeDocker::start_with_status(move |request, _| {
          if request == "GET /containers/json?all=1" {
            return (
              200,
              json!([{ "Id": id, "Names": ["/web"], "State": state,
                "ImageID": "sha256:other", "Created": created,
                "Mounts": [] }]),
            );
          }
          has_one_of_each(request)
        })
        .await;
      let outcome =
        outcomes(&docker.host, vec![container]).await.remove(0);
      (outcome, deletions(&docker).len())
    };
    for created in [json!(now), json!(now - 59 * 60), json!(0)] {
      let (outcome, deletions) =
        clean("created", created.clone()).await;
      let CleanOutcome::Failed { error } = outcome else {
        panic!("{created}: {outcome:?}");
      };
      assert!(error.contains("may be about to start"), "{error}");
      assert_eq!(deletions, 0, "{created}");
    }
    let deleted = (CleanOutcome::Deleted, 1);
    let hour_ago = json!(now - 61 * 60);
    assert_eq!(clean("created", hour_ago).await, deleted);
    assert_eq!(clean("exited", json!(now)).await, deleted);
  }

  #[tokio::test]
  async fn an_image_others_are_built_on_keeps_its_tags() {
    let (result, deletions) = clean_app(&["app:1"], |request, _| {
      if request == "GET /images/json?all=1" {
        let child = json!({ "Id": "sha256:child",
            "ParentId": app() });
        return (200, json!([{ "Id": app() }, child]));
      }
      has_one_of_each(request)
    })
    .await;
    assert_eq!(
      failed(&result),
      "Other images are built on it, delete those first"
    );
    assert!(deletions.is_empty());
  }

  /// The scan lists no image then. One from an older scan must stay
  /// too, whatever the state of the container.
  #[tokio::test]
  async fn no_image_goes_while_a_container_has_an_unknown_one() {
    for (state, id) in [
      ("running", ""),
      ("exited", ""),
      ("created", ""),
      // Podman 4 and later
      ("running", "sha256:"),
      ("exited", "sha256:"),
    ] {
      let (result, deletions) =
        clean_app(&["app:1"], move |request, _| match request {
          "GET /containers/json?all=1" => (
            200,
            json!([{ "Id": "pod", "Names": ["/my-pod"],
              "ImageID": id, "State": state, "Mounts": [] }]),
          ),
          "GET /containers/pod/json" => (
            200,
            json!({ "Image": id, "Mounts": [],
              "State": { "Status": state } }),
          ),
          _ => has_one_of_each(request),
        })
        .await;
      assert_eq!(result.outcome, in_use("my-pod"), "{state}");
      assert!(deletions.is_empty());
    }
  }

  #[tokio::test]
  async fn a_volume_is_compared_last() {
    let docker = FakeDocker::start_with_status(|request, _| {
      has_one_of_each(request)
    })
    .await;
    let volume = one_of_each().remove(2);
    let outcomes = outcomes(&docker.host, vec![volume]).await;
    assert_eq!(outcomes, [CleanOutcome::Deleted]);
    assert_eq!(
      docker.requests.lock().unwrap()[1..],
      [
        "GET /containers/json?all=1",
        "GET /volumes/data",
        "DELETE /volumes/data?force=false",
      ]
    );
  }

  #[tokio::test]
  async fn a_build_cache_which_stays_is_not_gone() {
    let clean = async |deleted: Value, kept: Value| {
      let docker =
        FakeDocker::start(move |request, _| match request {
          "POST /build/prune?all=true" => {
            Some(json!({ "CachesDeleted": deleted }))
          }
          "GET /system/df?type=build-cache&verbose=1" => {
            Some(kept.clone())
          }
          _ => None,
        })
        .await;
      let cache = item(DiskItemKind::BuildCache, BUILD_CACHE_ID);
      outcomes(&docker.host, vec![cache]).await.remove(0)
    };
    let failed = |error: &str| CleanOutcome::Failed {
      error: error.to_string(),
    };
    let entries = |in_use: bool| json!([{ "InUse": in_use }]);
    for kept in [
      json!({ "BuildCache": entries(true) }),
      json!({ "BuildCacheUsage": { "Items": entries(true) } }),
    ] {
      assert_eq!(
        clean(json!(null), kept.clone()).await,
        failed("a running build uses it")
      );
      // The rest of it is gone.
      assert_eq!(
        clean(json!(["x"]), kept).await,
        CleanOutcome::Deleted
      );
    }
    let kept = json!({ "BuildCache": entries(false) });
    assert_eq!(
      clean(json!([]), kept).await,
      failed("Docker kept it and doesn't tell why")
    );
    let none = json!({ "BuildCache": null });
    assert_eq!(
      clean(json!([]), none).await,
      CleanOutcome::AlreadyGone
    );
  }

  /// A deletion without an answer may still happen.
  #[tokio::test]
  async fn an_unanswered_deletion_is_not_confirmed() {
    for item in [
      item(DiskItemKind::BuildCache, BUILD_CACHE_ID),
      one_of_each().remove(0),
    ] {
      let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
      let host = format!("tcp://{}", listener.local_addr().unwrap());
      tokio::spawn(answer_until(listener, |request| {
        !request.starts_with("GET ")
      }));
      let outcomes = outcomes(&host, vec![item]).await;
      let [CleanOutcome::Failed { error }] = &outcomes[..] else {
        panic!("{outcomes:?}");
      };
      assert!(error.starts_with(NOT_CONFIRMED), "{error}");
    }
  }

  /// Answers as [has_one_of_each] until `goes_away` is true for a
  /// request.
  async fn answer_until(
    listener: tokio::net::TcpListener,
    mut goes_away: impl FnMut(&str) -> bool,
  ) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
      let (mut stream, _) = listener.accept().await.unwrap();
      let mut request = vec![0; 4096];
      let read = stream.read(&mut request).await.unwrap();
      let request = String::from_utf8_lossy(&request[..read]);
      let request = request.split(" HTTP").next().unwrap();
      if goes_away(request) {
        return;
      }
      let (status, body) = has_one_of_each(request);
      let body = body.to_string();
      let answer = format!(
        "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
      );
      stream.write_all(answer.as_bytes()).await.unwrap();
    }
  }

  #[tokio::test]
  async fn a_docker_which_stops_half_way_is_reported_per_item() {
    // Answers the requests for the container and then no more.
    let listener =
      tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("tcp://{}", listener.local_addr().unwrap());
    let mut answered = 0;
    tokio::spawn(answer_until(listener, move |_| {
      answered += 1;
      answered > 3
    }));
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

    /// The item which a scan would list for the image now.
    async fn image_item(&self, image: &str) -> CleanItem {
      CleanItem {
        tags: self.tags(image).await,
        ..item(DiskItemKind::Image, image)
      }
    }

    /// Creates an image from a container of `image`, as the old
    /// builder does for each step. Returns its id and its tag, and
    /// leaves no container.
    async fn child_image(&self, image: &str) -> (String, String) {
      let container =
        self.stopped_container("build", image, json!({})).await;
      let path = format!(
        "/commit?container={container}&repo={}&tag=child",
        self.name
      );
      let child = self.post(&path, b"{}".to_vec()).await;
      let tag = format!("{}:child", self.name);
      self.delete_later(format!("/images/{tag}"));
      let outcomes =
        self.clean(vec![item(DiskItemKind::Container, &container)]);
      assert_eq!(outcomes.await, [CleanOutcome::Deleted]);
      (child["Id"].as_str().unwrap().to_string(), tag)
    }

    async fn major_version(&self) -> u32 {
      let version = self.get("/version").await;
      let version = version["Version"].as_str().unwrap();
      version.split('.').next().unwrap().parse().unwrap()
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

    /// A container which ran and stopped: one which was only created
    /// may be about to start.
    async fn stopped_container(
      &self,
      suffix: &str,
      image: &str,
      host_config: Value,
    ) -> String {
      let id = self.container(suffix, image, host_config).await;
      self.start(&id).await;
      self.kill(&id).await;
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

  /// As compose leaves it until what it depends on is healthy.
  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn a_container_created_just_now_survives_with_its_image() {
    TestDocker::run(async |docker| {
      let image = docker.image().await;
      let id = docker.container("web", &image, json!({})).await;
      let outcomes = docker
        .clean(vec![
          item(Container, &id),
          docker.image_item(&image).await,
        ])
        .await;
      assert!(
        matches!(outcomes[0], CleanOutcome::Failed { .. }),
        "{outcomes:?}"
      );
      assert_eq!(
        outcomes[1],
        in_use(&format!("{}-web", docker.name))
      );
      docker.start(&id).await;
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
      let outcomes =
        docker.clean(vec![docker.image_item(&image).await]).await;
      assert_eq!(outcomes, [used.clone()]);
      assert_eq!(docker.tags(&image).await, both);
      // Neither does it lose one to a stopped container.
      docker.kill(&id).await;
      let outcomes =
        docker.clean(vec![docker.image_item(&image).await]).await;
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
      let outcomes =
        docker.clean(vec![docker.image_item(&image).await]).await;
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
      let (child, _) = docker.child_image(&base).await;
      let item = |image: CleanItem, created_at| CleanItem {
        created_at: Some(created_at),
        ..image
      };
      let base_item = item(docker.image_item(&base).await, 1000);
      let child_item = item(docker.image_item(&child).await, 2000);

      let outcomes = docker.clean(vec![base_item.clone()]).await;
      assert!(matches!(outcomes[..], [CleanOutcome::Failed { .. }]));
      assert_eq!(docker.tags(&base).await.len(), 2);

      let outcomes = docker.clean(vec![base_item, child_item]).await;
      assert_eq!(outcomes, vec![CleanOutcome::Deleted; 2]);
      for id in [base, child] {
        assert!(!docker.exists(&format!("/images/{id}/json")).await);
      }
    })
    .await;
  }

  /// Docker would delete it with the image built on it.
  #[tokio::test]
  #[ignore = "needs a throwaway Docker daemon at KOMODO_TEST_DOCKER_HOST"]
  async fn an_untagged_image_nobody_selected_survives() {
    TestDocker::run(async |docker| {
      let base = docker.image().await;
      let (child, _) = docker.child_image(&base).await;
      // Docker keeps the base without its tag, for the child.
      docker.delete_later(format!("/images/{base}"));
      let tag = format!("/images/{}:1?noprune=true", docker.name);
      docker.send(Method::DELETE, &tag, Vec::new()).await;
      let path = format!("/images/{base}/json");
      assert!(docker.exists(&path).await);
      let item = docker.image_item(&child).await;
      let outcomes = docker.clean(vec![item]).await;
      assert_eq!(outcomes, [CleanOutcome::Deleted]);
      assert!(docker.exists(&path).await);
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
      if docker.major_version().await < 29 {
        println!("skipped: this Docker can't mount images");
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
      let outcomes =
        docker.clean(vec![docker.image_item(&mounted).await]).await;
      assert_eq!(outcomes, [used.clone()]);

      docker.tag(&tag("own"), "model").await;
      let outcomes =
        docker.clean(vec![docker.image_item(&mounted).await]).await;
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
        docker.stopped_container("old", &image, json!({})).await;
      let response = clean_host(
        &docker.host,
        vec![
          docker.image_item(&image).await,
          item(Container, &container),
        ],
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
      let id = docker.stopped_container("db", &image, binds).await;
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
      let stopped =
        docker.stopped_container("old", &image, json!({})).await;
      let outcomes = docker
        .clean(vec![
          item(Container, &running),
          item(Container, "not an id"),
          item(Container, &stopped),
          docker.image_item(&image).await,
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
        docker.stopped_container("old", &image, json!({})).await;
      let items = vec![
        item(Container, &container),
        docker.image_item(&image).await,
        volume.clone(),
        CleanItem {
          kind: CiCache,
          id: format!("{}-never", docker.name),
          created_at: Some(1),
          tags: Vec::new(),
          digests: None,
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
