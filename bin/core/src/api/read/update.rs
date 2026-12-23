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
use futures_util::future::try_join_all;
use komodo_client::{
  api::read::{GetUpdate, ListUpdates, ListUpdatesResponse},
  entities::{
    ResourceTarget,
    permission::PermissionLevel,
    update::{Update, UpdateListItem},
    user::User,
  },
};
use mogh_resolver::Resolve;
use serde::Deserialize;

use crate::{
  helpers::{
    contents::{FileContentsAccess, target_file_contents_access},
    mask::SecretMasker,
    query::{
      check_update_query, user_query_error, user_query_max_time,
    },
    status::{NotFoundContext as _, request_object_id},
    update::{
      UpdateListFields, find_sealed_update, mask_update_for_access,
    },
  },
  permission::{
    check_user_target_access, is_own_send_alert,
    user_resource_target_query,
  },
  state::db_client,
};

use super::ReadArgs;

const UPDATES_PER_PAGE: i64 = 100;

/// The resource types which were removed (or are being removed) and
/// had a collection, as `(target.type, collection)`. An upgrade never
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
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListUpdatesResponse> {
    // The texts GetUpdate masks for a non admin can't be matched on
    // either: which Updates a query lists would tell what they hold.
    if !user.admin
      && let Some(query) = &self.query
    {
      check_update_query(query)?;
    }
    let query = user_resource_target_query(user, self.query).await?;

    let updates = find_update_list_items(
      query,
      FindOptions::builder()
        .sort(doc! { "start_ts": -1 })
        .skip(
          (self.page as u64).saturating_mul(UPDATES_PER_PAGE as u64),
        )
        .limit(UPDATES_PER_PAGE)
        .max_time(user_query_max_time(user))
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
  .map_err(|e| {
    user_query_error(e, "failed to pull updates from db")
  })?;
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

  let names =
    retired_names(updates.iter().map(|u| &u.target)).await?;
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

impl Resolve<ReadArgs> for GetUpdate {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Update> {
    request_object_id(&self.id)?;
    // Its texts are stored encrypted, and opened only once the user's
    // access is checked on the fields stored in plaintext: opening
    // them is work (up to 15 MiB to decrypt and inflate) which a user
    // without access must not get done.
    let stored = find_sealed_update(&self.id)
      .await
      .context("failed to query to db")?
      .not_found_context("no update exists with given id")?;
    // Transparent mode is applied by the target check,
    // which keeps System targets admin only.
    if user.admin
      || is_own_send_alert(
        stored.target(),
        stored.operation(),
        stored.operator(),
        user,
      )
    {
      return Ok(stored.open().await);
    }
    check_user_target_access(
      stored.target(),
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    // The texts quote the config, and some the files: masked without
    // Write, the files hidden without Inspect too.
    let access =
      target_file_contents_access(stored.target(), user).await?;
    let mut update = stored.open().await;
    if access != FileContentsAccess::Write {
      let masker = SecretMasker::load()
        .await
        .context("Failed to load the secrets to mask the Update")?;
      mask_update_for_access(&mut update, access, &masker);
    }
    Ok(update)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// History on a removed resource shows the name it still has in its
  /// old collection, and no other collection is read. Written as raw
  /// documents, so it holds as the types are removed.
  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn removed_targets_show_their_old_name() {
    let db =
      crate::state::init_test_db_client("removed_target_names").await;
    let [web, gone, other] = [(); 3].map(|_| ObjectId::new());
    // `Server` is a live type and `Widget` was never one: a resource
    // in their collections is not looked up.
    for (collection, id, name) in [
      ("Stack", web, "web"),
      ("Server", other, "host"),
      ("Widget", other, "thing"),
    ] {
      db.db
        .collection::<Document>(collection)
        .insert_one(doc! { "_id": id, "name": name })
        .await
        .unwrap();
    }
    let targets = [
      ("Stack", web),
      ("Stack", web),
      ("Stack", gone),
      ("Server", other),
      ("Widget", other),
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
    .map(|update| update.target_name)
    .collect::<Vec<_>>();
    let web = Some(String::from("web"));
    assert_eq!(names, [web.clone(), web, None, None, None]);
  }
}
