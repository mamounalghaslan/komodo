use std::{
  collections::{HashMap, HashSet},
  str::FromStr as _,
};

use anyhow::Context;
use database::mungos::{
  find::find_collect,
  mongodb::{
    bson::{Document, doc, oid::ObjectId, serde_helpers},
    options::FindOptions,
  },
};
use futures_util::future::{try_join, try_join_all};
use komodo_client::{
  api::read::{GetUpdate, ListUpdates, ListUpdatesResponse},
  entities::{
    ResourceTarget,
    update::{Update, UpdateListItem},
    user::User,
  },
};
use mogh_resolver::Resolve;
use serde::Deserialize;

use crate::{
  helpers::{
    status::{NotFoundContext as _, request_object_id},
    update::{UpdateListFields, find_sealed_update},
  },
  state::{all_resources_cache, db_client},
};

use super::ReadArgs;

const UPDATES_PER_PAGE: i64 = 100;

/// The resource types which were removed and had a
/// collection, as `(target.type, collection)`. An upgrade never
/// writes or drops these collections, so history can still show what
/// its targets were called. Read as plain documents, as the types of
/// these resources are gone. No other name is ever looked up.
const RETIRED_COLLECTIONS: [(&str, &str); 10] = [
  ("Swarm", "Swarm"),
  ("Stack", "Stack"),
  ("Deployment", "Deployment"),
  ("Build", "Build"),
  ("Builder", "Builder"),
  ("Repo", "Repo"),
  ("Procedure", "Procedure"),
  ("Action", "Action"),
  ("ResourceSync", "ResourceSync"),
  ("ServerTemplate", "ServerTemplate"),
];

impl Resolve<ReadArgs> for ListUpdates {
  async fn resolve(
    self,
    _: &ReadArgs,
  ) -> mogh_error::Result<ListUpdatesResponse> {
    let updates = find_update_list_items(
      self.query,
      FindOptions::builder()
        .sort(doc! { "start_ts": -1 })
        .skip(
          (self.page as u64).saturating_mul(UPDATES_PER_PAGE as u64),
        )
        .limit(UPDATES_PER_PAGE)
        .build(),
    )
    .await?;

    let next_page = if updates.len() == UPDATES_PER_PAGE as usize {
      Some(self.page + 1)
    } else {
      None
    };

    Ok(ListUpdatesResponse { updates, next_page })
  }
}

/// Finds the Updates matching `filter` as list items, with the
/// operator user ids resolved to usernames.
pub async fn find_update_list_items(
  filter: impl Into<Option<Document>>,
  mut options: FindOptions,
) -> anyhow::Result<Vec<UpdateListItem>> {
  options.projection = Some(doc! {
    "operation": 1,
    "start_ts": 1,
    "success": 1,
    "operator": 1,
    "target": 1,
    "status": 1,
    "no_op": 1,
    "version": 1,
    "other_data": 1,
  });
  let updates = find_collect(
    &db_client().updates.clone_with_type::<UpdateListFields>(),
    filter,
    options,
  )
  .await
  .context("failed to pull updates from db")?;
  if updates.is_empty() {
    return Ok(Vec::new());
  }

  #[derive(Deserialize)]
  struct Username {
    #[serde(
      rename = "_id",
      with = "serde_helpers::hex_string_as_object_id"
    )]
    id: String,
    username: String,
  }
  // Just the operators of these updates.
  let operator_ids = updates
    .iter()
    .filter(|u| !User::is_service_user(&u.operator))
    .filter_map(|u| ObjectId::from_str(&u.operator).ok())
    .collect::<HashSet<_>>();
  let usernames = if operator_ids.is_empty() {
    HashMap::new()
  } else {
    find_collect(
      &db_client().users.clone_with_type::<Username>(),
      doc! { "_id": { "$in": operator_ids.into_iter().collect::<Vec<_>>() } },
      FindOptions::builder()
        .projection(doc! { "username": 1 })
        .build(),
    )
    .await
    .context("failed to pull usernames from db")?
    .into_iter()
    .map(|u| (u.id, u.username))
    .collect::<HashMap<_, _>>()
  };

  let (names, servers) = try_join(
    retired_names(updates.iter().map(|u| &u.target)),
    old_servers(updates.iter().map(|u| &u.target)),
  )
  .await?;
  let updates = updates
    .into_iter()
    .map(|u| {
      let username = usernames.get(&u.operator).cloned();
      let mut item = u.into_list_item(username);
      item.target_name = names
        .get(&(
          item.target.type_name(),
          item.target.extract_variant_id().1.clone(),
        ))
        .cloned();
      if let ResourceTarget::Server(id) = &item.target
        && let Some(server) = servers.get(id)
      {
        item.target_name = Some(server.name.clone());
        item.target_template = server.template;
      }
      item
    })
    .collect();

  Ok(updates)
}

/// The names of the `targets` of [RETIRED_COLLECTIONS], by
/// `(target.type, target.id)`: one query per type, however many
/// Updates are listed. A resource which was deleted has none.
async fn retired_names(
  targets: impl Iterator<Item = &ResourceTarget>,
) -> anyhow::Result<HashMap<(String, String), String>> {
  let mut ids = HashMap::<_, HashSet<ObjectId>>::new();
  for target in targets {
    let type_name = target.type_name();
    if let Some(&(kind, collection)) = RETIRED_COLLECTIONS
      .iter()
      .find(|(kind, _)| *kind == type_name)
      && let Ok(id) =
        ObjectId::from_str(target.extract_variant_id().1)
    {
      ids.entry((kind, collection)).or_default().insert(id);
    }
  }
  let found =
    try_join_all(ids.into_iter().map(|((kind, collection), ids)| async move {
      let resources = find_collect(
        &db_client().db.collection::<Document>(collection),
        doc! { "_id": { "$in": ids.into_iter().collect::<Vec<_>>() } },
        FindOptions::builder().projection(doc! { "name": 1 }).build(),
      )
      .await
      .with_context(|| {
        format!("failed to pull {kind} names from db")
      })?;
      anyhow::Ok(resources.into_iter().filter_map(move |resource| {
        let id = resource.get_object_id("_id").ok()?.to_hex();
        let name = resource.get_str("name").ok()?.to_string();
        Some(((kind.to_string(), id), name))
      }))
    }))
    .await?;
  Ok(found.into_iter().flatten().collect())
}

/// A Server which Core no longer knows.
struct OldServer {
  name: String,
  /// Whether it is a template of 2.4. Otherwise it was deleted.
  template: bool,
}

/// Those of the `targets` which are Servers Core no longer knows, by
/// id: templates have their name in their document, which is kept. A
/// deleted one has it in what it left behind, see
/// [deleted_server_name].
async fn old_servers(
  targets: impl Iterator<Item = &ResourceTarget>,
) -> anyhow::Result<HashMap<String, OldServer>> {
  let known = all_resources_cache().load();
  let mut ids = targets
    .filter_map(|target| match target {
      ResourceTarget::Server(id)
        if !known.servers.contains_key(id) =>
      {
        ObjectId::from_str(id).ok()
      }
      _ => None,
    })
    .collect::<HashSet<_>>();
  if ids.is_empty() {
    return Ok(HashMap::new());
  }
  let templates = find_collect(
    &db_client().servers.clone_with_type::<Document>(),
    doc! {
      "_id": { "$in": ids.iter().copied().collect::<Vec<_>>() },
      "template": true,
    },
    FindOptions::builder()
      .projection(doc! { "name": 1 })
      .build(),
  )
  .await
  .context("failed to pull server template names from db")?;
  let mut servers = HashMap::new();
  for template in templates {
    if let (Ok(id), Ok(name)) =
      (template.get_object_id("_id"), template.get_str("name"))
    {
      ids.remove(&id);
      let name = name.to_string();
      servers.insert(
        id.to_hex(),
        OldServer {
          name,
          template: true,
        },
      );
    }
  }
  let deleted = try_join_all(ids.into_iter().map(|id| async move {
    let id = id.to_hex();
    let name = deleted_server_name(&id).await?;
    anyhow::Ok(name.map(|name| {
      let template = false;
      (id, OldServer { name, template })
    }))
  }))
  .await?;
  servers.extend(deleted.into_iter().flatten());
  Ok(servers)
}

/// The name in the last disk scan of the Server, or else in its last
/// alert: a delete keeps both.
async fn deleted_server_name(
  id: &str,
) -> anyhow::Result<Option<String>> {
  let db = db_client();
  let scan = db
    .disk_scans
    .clone_with_type::<Document>()
    .find_one(doc! { "server_id": id })
    .sort(doc! { "started_at": -1 })
    .projection(doc! { "server_name": 1 })
    .await
    .context("failed to pull the name of a server from its scans")?;
  if let Some(scan) = scan
    && let Ok(name) = scan.get_str("server_name")
    && !name.is_empty()
  {
    return Ok(Some(name.to_string()));
  }
  let alert = db
    .alerts
    .clone_with_type::<Document>()
    .find_one(doc! {
      "target.type": "Server",
      "target.id": id,
      "data.data.name": { "$gt": "" },
    })
    .sort(doc! { "ts": -1 })
    .projection(doc! { "data.data.name": 1 })
    .await
    .context("failed to pull the name of a server from its alerts")?;
  Ok(alert.and_then(|alert| {
    let data = alert.get_document("data").ok()?;
    let data = data.get_document("data").ok()?;
    data.get_str("name").ok().map(String::from)
  }))
}

impl Resolve<ReadArgs> for GetUpdate {
  async fn resolve(self, _: &ReadArgs) -> mogh_error::Result<Update> {
    request_object_id(&self.id)?;
    let stored = find_sealed_update(&self.id)
      .await
      .context("failed to query to db")?
      .not_found_context("no update exists with given id")?;
    Ok(stored.open().await)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// History on a removed resource shows the name it still has in its
  /// old collection, and no other collection is read. Of a Server
  /// which is gone, it shows the name of the template of 2.4, or the
  /// one in the last scan or alert. Written as raw documents, so it
  /// holds as the types are removed.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn removed_targets_show_their_old_name() {
    let db =
      crate::state::init_test_db_client("removed_target_names").await;
    let [web, gone, other, blueprint, scanned, alerted] =
      [(); 6].map(|_| ObjectId::new());
    // `Server` is a live type, only its templates are looked up, and
    // `Widget` was never one.
    for (collection, id, name) in [
      ("Stack", web, "web"),
      ("Server", other, "host"),
      ("Widget", other, "thing"),
      ("Server", blueprint, "blueprint"),
    ] {
      let mut document = doc! { "_id": id, "name": name };
      if id == blueprint {
        document.insert("template", true);
      }
      db.db
        .collection::<Document>(collection)
        .insert_one(document)
        .await
        .unwrap();
    }
    let alert = |id: ObjectId, ts: i64, name: &str| {
      doc! {
        "ts": ts,
        "target": { "type": "Server", "id": id.to_hex() },
        "data": { "type": "ServerDisk", "data": { "name": name } },
      }
    };
    db.alerts
      .clone_with_type::<Document>()
      .insert_many([
        alert(scanned, 9, "only in an alert"),
        alert(alerted, 1, "before a rename"),
        alert(alerted, 2, "db-1"),
      ])
      .await
      .unwrap();
    db.disk_scans
      .clone_with_type::<Document>()
      .insert_many([(1, "before a rename"), (2, "gpu-1")].map(
        |(started_at, name)| {
          doc! {
            "server_id": scanned.to_hex(),
            "server_name": name,
            "started_at": started_at,
          }
        },
      ))
      .await
      .unwrap();
    let targets = [
      ("Stack", web),
      ("Stack", web),
      ("Stack", gone),
      ("Server", other),
      ("Widget", other),
      ("Server", blueprint),
      ("Server", scanned),
      ("Server", alerted),
    ];
    db.updates
      .clone_with_type::<Document>()
      .insert_many(targets.iter().enumerate().map(
        |(i, (kind, id))| {
          doc! {
            "operation": "LaunchServer",
            "start_ts": (targets.len() - i) as i64,
            "success": true,
            "operator": "System",
            "target": { "type": *kind, "id": id.to_hex() },
            "status": "Complete",
          }
        },
      ))
      .await
      .unwrap();
    let names = find_update_list_items(
      None,
      FindOptions::builder().sort(doc! { "start_ts": -1 }).build(),
    )
    .await
    .unwrap()
    .into_iter()
    .map(|update| (update.target_name, update.target_template))
    .collect::<Vec<_>>();
    let names = names
      .iter()
      .map(|(name, template)| (name.as_deref(), *template))
      .collect::<Vec<_>>();
    assert_eq!(
      names,
      [
        (Some("web"), false),
        (Some("web"), false),
        (None, false),
        (None, false),
        (None, false),
        (Some("blueprint"), true),
        (Some("gpu-1"), false),
        (Some("db-1"), false),
      ]
    );
  }
}
