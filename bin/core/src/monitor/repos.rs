//! What the status refresh of a Server reads of the Repos on it: a
//! handful of fields of each, read with a projection.

use std::collections::HashMap;

use database::mungos::mongodb::bson::{Document, doc};
use komodo_client::entities::{
  repo::{Repo, RepoConfig, RepoInfo},
  server::Server,
};
use serde::Deserialize;

use crate::resource;

/// The Repos on the Server, for a refresh of the one Server. Each
/// holds only the fields the refresh reads, the rest is left default.
pub async fn of_server(server: &Server) -> Vec<Repo> {
  read(doc! { "config.server_id": &server.id }).await
}

/// [of_server] for every Server at once, by Server id: one read for
/// the monitoring tick, rather than one per Server.
pub async fn of_every_server() -> HashMap<String, Vec<Repo>> {
  let repos =
    read(doc! { "config.server_id": { "$exists": true, "$ne": "" } })
      .await;
  let mut by_server = HashMap::<String, Vec<Repo>>::new();
  for repo in repos {
    by_server
      .entry(repo.config.server_id.clone())
      .or_default()
      .push(repo);
  }
  by_server
}

/// The Repos matching `filter`. A failure to read the collection is
/// logged and reads none.
async fn read(filter: Document) -> Vec<Repo> {
  match resource::find_skipping_invalid::<Repo, HostedRepo>(
    filter,
    HostedRepo::projection(),
  )
  .await
  {
    Ok(repos) => {
      repos.into_iter().map(HostedRepo::into_repo).collect()
    }
    Err(e) => {
      error!(
        "Failed to read the Repos to refresh their status | {e:#}"
      );
      Vec::new()
    }
  }
}

/// What the refresh reads of a Repo: its Server, where its clone is
/// and when Komodo last pulled it.
#[derive(Deserialize)]
struct HostedRepo {
  #[serde(
    rename = "_id",
    with = "database::mungos::mongodb::bson::serde_helpers::hex_string_as_object_id"
  )]
  id: String,
  name: String,
  #[serde(default)]
  config: HostedRepoConfig,
  #[serde(default)]
  info: HostedRepoInfo,
}

#[derive(Default, Deserialize)]
struct HostedRepoConfig {
  #[serde(default)]
  server_id: String,
  #[serde(default)]
  path: String,
}

#[derive(Default, Deserialize)]
struct HostedRepoInfo {
  #[serde(default)]
  last_pulled_at: i64,
}

impl HostedRepo {
  fn projection() -> Document {
    doc! {
      "_id": 1,
      "name": 1,
      "config.server_id": 1,
      "config.path": 1,
      "info.last_pulled_at": 1,
    }
  }

  fn into_repo(self) -> Repo {
    Repo {
      id: self.id,
      name: self.name,
      config: RepoConfig {
        server_id: self.config.server_id,
        path: self.config.path,
        ..Default::default()
      },
      info: RepoInfo {
        last_pulled_at: self.info.last_pulled_at,
        ..Default::default()
      },
      ..Default::default()
    }
  }
}

#[cfg(test)]
mod tests {
  use database::bson::{Bson, from_document, to_document};

  use super::*;

  /// The `projection` of `document`, as the database returns it: the
  /// projected (dotted) paths only.
  fn project(document: &Document, projection: &Document) -> Document {
    let mut projected = Document::new();
    for path in projection.keys() {
      let mut source = document;
      let mut target = &mut projected;
      let mut parts = path.split('.').peekable();
      while let Some(part) = parts.next() {
        let Some(value) = source.get(part) else {
          break;
        };
        if parts.peek().is_none() {
          target.insert(part, value.clone());
          break;
        }
        let Bson::Document(inner) = value else {
          break;
        };
        source = inner;
        if !target.contains_key(part) {
          target.insert(part, Document::new());
        }
        target = target.get_document_mut(part).unwrap();
      }
    }
    projected
  }

  #[test]
  fn repos_are_read_with_what_the_refresh_needs() {
    let repo = Repo {
      id: database::bson::oid::ObjectId::new().to_hex(),
      name: String::from("repo"),
      config: RepoConfig {
        server_id: String::from("server"),
        path: String::from("/repos/repo"),
        ..Default::default()
      },
      info: RepoInfo {
        last_pulled_at: 7,
        ..Default::default()
      },
      ..Default::default()
    };
    let projected = project(
      &to_document(&repo).unwrap(),
      &HostedRepo::projection(),
    );
    let hosted =
      from_document::<HostedRepo>(projected).unwrap().into_repo();
    assert_eq!(
      (hosted.id, hosted.name, hosted.config.server_id),
      (repo.id, repo.name, repo.config.server_id)
    );
    assert_eq!(hosted.config.path, repo.config.path);
    assert_eq!(hosted.info.last_pulled_at, 7);
  }
}
