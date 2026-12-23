use std::{collections::HashMap, future::Future};

use anyhow::Context;
use database::{
  bson::Document, mongo_indexed::doc, mungos::find::find_collect,
};
use futures_util::TryStreamExt;
use komodo_client::entities::{
  Operation, ResourceTarget,
  alerter::Alerter,
  build::Build,
  builder::Builder,
  permission::{
    Permission, PermissionLevel, PermissionLevelAndSpecifics,
  },
  repo::Repo,
  resource::Resource,
  server::Server,
  user::User,
  user_group::UserGroup,
};

use crate::{
  config::core_config,
  helpers::{
    all_resources::AllResourcesById,
    query::{
      check_user_query, get_user_user_groups, user_target_query,
    },
    status::{NotFound, forbidden},
  },
  resource::{KomodoResource, get, list_all_resources},
  state::{all_resources_cache, db_client},
};

pub async fn get_check_permissions<T: KomodoResource>(
  id_or_name: &str,
  user: &User,
  required_permissions: PermissionLevelAndSpecifics,
) -> anyhow::Result<Resource<T::Config, T::Info>> {
  let resource = get::<T>(id_or_name).await?;

  // Allow all if admin
  if user.admin {
    return Ok(resource);
  }

  let user_permissions =
    user_permission_on_loaded::<T>(user, &resource).await?;

  if (
    // Allow if its just read or below, and transparent mode enabled
    (required_permissions.level <= PermissionLevel::Read && core_config().transparent_mode)
    // Allow if resource has base permission level greater than or equal to required permission level
    || resource.base_permission.level >= required_permissions.level
  ) && user_permissions
    .fulfills_specific(&required_permissions.specific)
  {
    return Ok(resource);
  }

  if user_permissions.fulfills(&required_permissions) {
    Ok(resource)
  } else {
    Err(forbidden(format!(
      "User does not have required permissions on this {}. Must have at least {} permissions{}",
      T::resource_type(),
      required_permissions.level,
      required_specifics_for_log(&required_permissions)
    )))
  }
}

/// Ends the `403` message listing what's required.
fn required_specifics_for_log(
  required: &PermissionLevelAndSpecifics,
) -> String {
  if required.specific.is_empty() {
    String::new()
  } else {
    format!(
      ", as well as these specific permissions: [{}]",
      required.specifics_for_log()
    )
  }
}

pub async fn get_user_permission_on_resource<T: KomodoResource>(
  user: &User,
  resource_id: &str,
) -> anyhow::Result<PermissionLevelAndSpecifics> {
  // Admin returns early with max permissions
  if user.admin {
    return Ok(PermissionLevel::Write.all());
  }
  let resource = get::<T>(resource_id).await?;
  user_permission_on_loaded::<T>(user, &resource).await
}

/// [get_user_permission_on_resource] for a resource already loaded.
async fn user_permission_on_loaded<T: KomodoResource>(
  user: &User,
  resource: &Resource<T::Config, T::Info>,
) -> anyhow::Result<PermissionLevelAndSpecifics> {
  // Admin returns early with max permissions
  if user.admin {
    return Ok(PermissionLevel::Write.all());
  }

  let resource_type = T::resource_type();
  let resource_id = resource.id.as_str();
  let mut permission = PermissionLevelAndSpecifics {
    level: if core_config().transparent_mode {
      PermissionLevel::Read
    } else {
      PermissionLevel::None
    },
    specific: Default::default(),
  };

  // Add in the resource level global base permissions
  if resource.base_permission.level > permission.level {
    permission.level = resource.base_permission.level;
  }
  permission
    .specific
    .extend(resource.base_permission.specific.iter().cloned());

  // Overlay users base on resource variant
  if let Some(user_permission) = user.all.get(&resource_type).cloned()
  {
    if user_permission.level > permission.level {
      permission.level = user_permission.level;
    }
    permission.specific.extend(user_permission.specific);
  }

  // Overlay any user groups base on resource variant
  let groups = get_user_user_groups(&user.id).await?;
  for group in &groups {
    if let Some(group_permission) =
      group.all.get(&resource_type).cloned()
    {
      if group_permission.level > permission.level {
        permission.level = group_permission.level;
      }
      permission.specific.extend(group_permission.specific);
    }
  }

  // Overlay any specific permissions
  let permission = find_collect(
    &db_client().permissions,
    doc! {
      "$or": user_target_query(&user.id, &groups)?,
      "resource_target.type": resource_type.as_ref(),
      "resource_target.id": resource_id
    },
    None,
  )
  .await
  .context("failed to query db for permissions")?
  .into_iter()
  // get the max resource permission user has between personal / any user groups
  .fold(permission, |mut permission, resource_permission| {
    permission.elevate(&resource_permission);
    permission
  });
  Ok(permission)
}

/// Combines the permission table rows of a user on resources of one
/// type into one per resource id, the way [user_permission_on_loaded]
/// does for a single resource: the highest level of the user's own
/// row, their groups' rows and the everyone groups' rows on it, with
/// the specifics of all of them. A user can have several rows on a
/// resource, eg. their own and their group's.
fn combine_permission_rows(
  rows: impl IntoIterator<Item = Permission>,
) -> HashMap<String, PermissionLevelAndSpecifics> {
  let mut combined =
    HashMap::<String, PermissionLevelAndSpecifics>::new();
  for row in rows {
    combined
      .entry(row.resource_target.extract_variant_id().1.to_string())
      .or_default()
      .elevate(&row);
  }
  combined
}

/// Precomputed user permissions for listing resources of a type.
/// Load with [load_list_permits], then check visibility of
/// each resource with [ListPermits::permitted].
pub enum ListPermits {
  /// The user can see all resources of the type,
  /// eg. admin, transparent mode, or 'all' access on the variant.
  Unrestricted,
  /// Visibility must be checked per-resource
  /// against the permissions table.
  Fine(FineListPermits),
}

pub struct FineListPermits {
  required: PermissionLevelAndSpecifics,
  base: PermissionLevelAndSpecifics,
  permission_by_resource_id:
    HashMap<String, PermissionLevelAndSpecifics>,
}

pub async fn load_list_permits<T: KomodoResource>(
  user: &User,
  required: PermissionLevelAndSpecifics,
) -> anyhow::Result<ListPermits> {
  load_list_permits_with_groups::<T>(user, required, None).await
}

/// [load_list_permits], with the user's groups when the caller
/// already has them (they are only queried when needed otherwise).
async fn load_list_permits_with_groups<T: KomodoResource>(
  user: &User,
  required: PermissionLevelAndSpecifics,
  groups: Option<&[UserGroup]>,
) -> anyhow::Result<ListPermits> {
  // Check admin
  if user.admin {
    return Ok(ListPermits::Unrestricted);
  }

  let mut base = PermissionLevelAndSpecifics {
    level: if core_config().transparent_mode {
      PermissionLevel::Read
    } else {
      PermissionLevel::None
    },
    specific: Default::default(),
  };

  // 'transparent_mode' early return.
  if base.fulfills(&required) {
    return Ok(ListPermits::Unrestricted);
  }

  let resource_type = T::resource_type();

  // Check user 'all' on variant
  if let Some(all_permission) = user.all.get(&resource_type) {
    base.elevate(all_permission);
    // 'user.all' early return.
    if base.fulfills(&required) {
      return Ok(ListPermits::Unrestricted);
    }
  }

  // Check user groups 'all' on variant
  let loaded;
  let groups = match groups {
    Some(groups) => groups,
    None => {
      loaded = get_user_user_groups(&user.id).await?;
      loaded.as_slice()
    }
  };
  for group in groups {
    if let Some(all_permission) = group.all.get(&resource_type) {
      base.elevate(all_permission);
      // 'group.all' early return.
      if base.fulfills(&required) {
        return Ok(ListPermits::Unrestricted);
      }
    }
  }

  // Pull any permissions on the variant using the permissions table
  let permissions = find_collect(
    &db_client().permissions,
    doc! {
      "$or": user_target_query(&user.id, groups)?,
      "resource_target.type": resource_type.as_ref(),
    },
    None,
  )
  .await
  .context("failed to query permissions on db")?;

  let permission_by_resource_id =
    combine_permission_rows(permissions);

  Ok(ListPermits::Fine(FineListPermits {
    required,
    base,
    permission_by_resource_id,
  }))
}

impl ListPermits {
  /// Check whether the user can see the given resource.
  pub fn permitted<T: KomodoResource>(
    &self,
    resource: &Resource<T::Config, T::Info>,
  ) -> bool {
    let ListPermits::Fine(fine) = self else {
      return true;
    };

    let mut perm = if let Some(perm) =
      fine.permission_by_resource_id.get(&resource.id)
    {
      fine.base.join(perm)
    } else {
      fine.base.clone()
    };
    // Add in the resource level base permissions,
    // matching [get_user_permission_on_resource].
    perm.elevate(&resource.base_permission);
    perm.fulfills(&fine.required)
  }
}

pub async fn list_resources_for_user<T: KomodoResource>(
  filters: impl Into<Option<Document>>,
  limit: impl Into<Option<i64>>,
  skip: impl Into<Option<u64>>,
  user: &User,
  permission: PermissionLevelAndSpecifics,
) -> anyhow::Result<Vec<Resource<T::Config, T::Info>>> {
  let permits = load_list_permits::<T>(user, permission).await?;

  if let ListPermits::Unrestricted = permits {
    return list_all_resources::<T>(filters, limit, skip).await;
  }

  list_resources_with_permits::<T, _>(
    &permits,
    filters.into(),
    limit.into(),
    skip.into(),
    |resource| async move { Some(resource) },
  )
  .await
}

/// Drive the cursor directly, checking each resource against the
/// user permissions and the additional `filter` (eg. by state
/// computed from the in memory caches), with limit / skip applied
/// in memory after the filters. Stops pulling from the cursor as
/// soon as the limit is reached, and avoids collecting resources
/// the user cannot see.
///
/// `filter` receives each resource by value, and returns
/// `Some(resource)` to keep it in the results, or `None` to drop it.
pub async fn list_resources_with_permits<T: KomodoResource, F>(
  permits: &ListPermits,
  filters: Option<Document>,
  limit: Option<i64>,
  skip: Option<u64>,
  filter: impl Fn(Resource<T::Config, T::Info>) -> F,
) -> anyhow::Result<Vec<Resource<T::Config, T::Info>>>
where
  F: Future<Output = Option<Resource<T::Config, T::Info>>> + Send,
{
  let mut cursor = T::coll()
    .find(filters.unwrap_or_default())
    .sort(doc! { "name": 1 })
    .await
    .with_context(|| {
      format!("Failed to query db for {}s", T::resource_type())
    })?;

  let limit = limit.unwrap_or_default().max(0) as usize;
  let skip = skip.unwrap_or_default();
  let mut skipped = 0;
  let mut resources = Vec::new();

  while let Some(mut resource) = cursor
    .try_next()
    .await
    .context("Failed to pull next resource from db cursor")?
  {
    if !permits.permitted::<T>(&resource) {
      continue;
    }
    crate::resource::contents::open_config::<T>(
      &resource.id,
      &mut resource.config,
    );
    let Some(resource) = filter(resource).await else {
      continue;
    };
    if skipped < skip {
      skipped += 1;
      continue;
    }
    resources.push(resource);
    if limit != 0 && resources.len() >= limit {
      break;
    }
  }

  Ok(resources)
}

/// The ids of the resources of type `T` (matching `filters`) the user
/// has `permission` on. None when no id filter is needed: the user
/// has it on every `T` (eg. transparent mode, or a group with access
/// to all of the type).
///
/// Without `filters` the resources are checked on the all resources
/// cache (reloaded after every write and every 15 s), rather than
/// every document of the collection streamed from the database.
pub async fn list_resource_ids_for_user<T: KomodoResource>(
  filters: Option<Document>,
  user: &User,
  permission: PermissionLevelAndSpecifics,
) -> anyhow::Result<Option<Vec<String>>> {
  let permits = load_list_permits::<T>(user, permission).await?;

  if let ListPermits::Unrestricted = permits {
    return Ok(None);
  }

  let Some(filters) = filters else {
    let all = all_resources_cache().load_full();
    return Ok(Some(readable_ids::<T>(&permits, T::cached(&all))));
  };

  let ids = list_resources_with_permits::<T, _>(
    &permits,
    Some(filters),
    None,
    None,
    |resource| async move { Some(resource) },
  )
  .await?
  .into_iter()
  .map(|resource| resource.id)
  .collect();

  Ok(Some(ids))
}

/// Whether the Update is of a `SendAlert` the user ran. It is the
/// only execution on `System` open to non admins, who can follow its
/// Update (a client polls it). The other Updates
/// of `System` stay admin only.
pub fn is_own_send_alert(
  target: &ResourceTarget,
  operation: &Operation,
  operator: &str,
  user: &User,
) -> bool {
  matches!(target, ResourceTarget::System(_))
    && *operation == Operation::SendAlert
    && operator == user.id
}

/// Matches the Updates [is_own_send_alert] allows. Never matches
/// an Alert (they have no operation).
fn own_send_alert_query(user: &User) -> Document {
  doc! {
    "target.type": "System",
    "operation": Operation::SendAlert.to_string(),
    "operator": &user.id,
  }
}

/// Usable for Update and Alert queries. A target which was deleted
/// matches only by a permission on every resource of its type, as
/// with [check_user_target_access]. System targets (maintenance,
/// variables, providers, users...) only match for admins, also in
/// transparent mode, which covers the resources, except the user's
/// own `SendAlert` Updates ([is_own_send_alert]). A non admin's
/// `incoming_query` may only match on values ([check_user_query]).
pub async fn user_resource_target_query(
  user: &User,
  incoming_query: Option<Document>,
) -> anyhow::Result<Option<Document>> {
  if user.admin {
    return Ok(incoming_query);
  }
  if let Some(query) = &incoming_query {
    check_user_query(query)?;
  }
  if core_config().transparent_mode {
    let visible = doc! {
      "$or": [
        { "target.type": { "$ne": "System" } },
        own_send_alert_query(user),
      ]
    };
    Ok(Some(match incoming_query {
      Some(query) => doc! { "$and": [visible, query] },
      None => visible,
    }))
  } else {
    // The groups are shared by the lookups.
    let groups = get_user_user_groups(&user.id).await?;
    let groups = groups.as_slice();
    let (
      server_query,
      build_query,
      repo_query,
      builder_query,
      alerter_query,
    ) = tokio::try_join!(
      readable_target_query::<Server>(user, groups),
      readable_target_query::<Build>(user, groups),
      readable_target_query::<Repo>(user, groups),
      readable_target_query::<Builder>(user, groups),
      readable_target_query::<Alerter>(user, groups),
    )?;

    let visible = doc! {
      "$or": [
        server_query,
        build_query,
        repo_query,
        builder_query,
        alerter_query,
        own_send_alert_query(user),
      ]
    };
    let query = match incoming_query {
      Some(query) => doc! { "$and": [visible, query] },
      None => visible,
    };

    Ok(Some(query))
  }
}

/// Matches the Update / Alert targets of type `T` the user can read:
/// all of them when the user can read every `T` (eg. a user group
/// with Read on the type), else those with the ids of the readable ones.
///
/// The readable ones are checked on the all resources cache
/// (reloaded after every write and every 15 s), not read from the
/// database: every non admin's ListUpdates / ListAlerts (refetched
/// on each update the UI's socket gets) streamed every document of
/// the resource collections, configs included, for their ids.
async fn readable_target_query<T: KomodoResource>(
  user: &User,
  groups: &[UserGroup],
) -> anyhow::Result<Document> {
  let resource_type = T::resource_type();
  let permits = load_list_permits_with_groups::<T>(
    user,
    PermissionLevel::Read.into(),
    Some(groups),
  )
  .await?;
  if let ListPermits::Unrestricted = permits {
    return Ok(doc! { "target.type": resource_type.as_ref() });
  }
  let all = all_resources_cache().load_full();
  let ids = readable_ids::<T>(&permits, T::cached(&all));
  Ok(doc! {
    "target.type": resource_type.as_ref(),
    "target.id": { "$in": ids },
  })
}

/// The resources of type `T` in the all resources cache `all` which
/// the user has `permission` on, without reading their collection:
/// for the counts and lists the UI polls every few seconds (eg. the
/// dashboard summaries). Only a non admin's groups and permission
/// rows are read (small, indexed). The cache is reloaded after every
/// resource write and every 15 s.
pub async fn cached_resources_for_user<'a, T: KomodoResource>(
  all: &'a AllResourcesById,
  user: &User,
  permission: PermissionLevelAndSpecifics,
) -> anyhow::Result<Vec<&'a Resource<T::Config, T::Info>>> {
  let permits = load_list_permits::<T>(user, permission).await?;
  let mut resources = Vec::new();
  for resource in T::cached(all).values() {
    if permits.permitted::<T>(resource) {
      resources.push(resource);
    }
  }
  Ok(resources)
}

/// The ids of the `resources` the permits allow.
fn readable_ids<T: KomodoResource>(
  permits: &ListPermits,
  resources: &HashMap<String, Resource<T::Config, T::Info>>,
) -> Vec<String> {
  let mut ids = Vec::new();
  for resource in resources.values() {
    if permits.permitted::<T>(resource) {
      ids.push(resource.id.clone());
    }
  }
  ids
}

/// Check the user's access to the target stored on an Update or
/// Alert, agreeing with what the Update and Alert lists show
/// ([user_resource_target_query]), including for a target which was
/// deleted since ([check_target]).
pub async fn check_user_target_access(
  target: &ResourceTarget,
  user: &User,
  required: PermissionLevelAndSpecifics,
) -> anyhow::Result<()> {
  match target {
    ResourceTarget::System(_) => Err(forbidden(
      "User must be admin to view System updates and alerts",
    )),
    ResourceTarget::Server(id) => {
      check_target::<Server>(id, user, required).await
    }
    ResourceTarget::Build(id) => {
      check_target::<Build>(id, user, required).await
    }
    ResourceTarget::Repo(id) => {
      check_target::<Repo>(id, user, required).await
    }
    ResourceTarget::Builder(id) => {
      check_target::<Builder>(id, user, required).await
    }
    ResourceTarget::Alerter(id) => {
      check_target::<Alerter>(id, user, required).await
    }
    // Nothing can grant a permission on a removed type: this agrees
    // with the lists, which show its history to admins, and to
    // everyone in transparent mode.
    ResourceTarget::Removed { r#type, .. } => {
      if user.admin
        || (core_config().transparent_mode
          && required.level <= PermissionLevel::Read
          && required.specific.is_empty())
      {
        Ok(())
      } else {
        Err(forbidden(format!(
          "User must be admin to view the history of the removed type {type}",
          type = r#type
        )))
      }
    }
  }
}

/// [get_check_permissions] on a target id stored on an Update or
/// Alert. A target which is gone took the permissions on it with
/// it, so only those on every resource of its type can still allow
/// the request: exactly when the lists show its history
/// ([ListPermits::Unrestricted]). Otherwise it's a `403`, not a
/// `404`: the Update or Alert the request names was found.
async fn check_target<T: KomodoResource>(
  id: &str,
  user: &User,
  required: PermissionLevelAndSpecifics,
) -> anyhow::Result<()> {
  // Transparent mode gives Read on every resource of the type,
  // existing or deleted: no need to look them up.
  if core_config().transparent_mode
    && required.level <= PermissionLevel::Read
    && required.specific.is_empty()
  {
    return Ok(());
  }
  match get_check_permissions::<T>(id, user, required.clone()).await {
    Ok(_) => return Ok(()),
    Err(e) if e.downcast_ref::<NotFound>().is_some() => {}
    Err(e) => return Err(e),
  }
  if let ListPermits::Unrestricted =
    load_list_permits::<T>(user, required.clone()).await?
  {
    return Ok(());
  }
  Err(forbidden(format!(
    "User does not have required permissions on this {}, which was deleted. Must have at least {} permissions on every {}{}",
    T::resource_type(),
    required.level,
    T::resource_type(),
    required_specifics_for_log(&required)
  )))
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::permission::{
    SpecificPermission, UserTarget,
  };

  use super::*;

  fn row(
    user_target: UserTarget,
    repo: &str,
    level: PermissionLevel,
    specific: &[SpecificPermission],
  ) -> Permission {
    Permission {
      id: Default::default(),
      user_target,
      resource_target: ResourceTarget::Repo(repo.to_string()),
      level,
      specific: specific.iter().cloned().collect(),
    }
  }

  /// The readable ids come from the cached resources: a permission
  /// row, or the resource's own base permission, makes one readable.
  #[test]
  fn readable_ids_are_checked_on_the_cached_resources() {
    let repo = |id: &str, base: PermissionLevel| Repo {
      id: id.to_string(),
      name: id.to_string(),
      base_permission: base.into(),
      ..Default::default()
    };
    let cached = HashMap::from(
      [
        repo("granted", PermissionLevel::None),
        repo("hidden", PermissionLevel::None),
        repo("public", PermissionLevel::Read),
      ]
      .map(|repo| (repo.id.clone(), repo)),
    );
    let permits = ListPermits::Fine(FineListPermits {
      required: PermissionLevel::Read.into(),
      base: PermissionLevel::None.into(),
      permission_by_resource_id: combine_permission_rows([row(
        UserTarget::User(String::from("alice")),
        "granted",
        PermissionLevel::Read,
        &[],
      )]),
    });
    let mut ids = readable_ids::<Repo>(&permits, &cached);
    ids.sort();
    assert_eq!(ids, ["granted", "public"]);
    // Unrestricted lists need no ids at all.
    let all = ListPermits::Unrestricted;
    assert_eq!(readable_ids::<Repo>(&all, &cached).len(), 3);
  }

  #[test]
  fn list_permissions_combine_every_row_of_a_resource() {
    let user = || UserTarget::User(String::from("alice"));
    let group = || UserTarget::UserGroup(String::from("everyone"));
    // Whichever row comes last, the highest level and all the
    // specifics of the user's own and group rows count.
    for rows in [
      vec![
        row(user(), "x", PermissionLevel::Execute, &[]),
        row(
          group(),
          "x",
          PermissionLevel::Read,
          &[SpecificPermission::Logs],
        ),
      ],
      vec![
        row(
          group(),
          "x",
          PermissionLevel::Read,
          &[SpecificPermission::Logs],
        ),
        row(user(), "x", PermissionLevel::Execute, &[]),
      ],
    ] {
      let combined = combine_permission_rows(rows);
      let x = &combined["x"];
      assert_eq!(x.level, PermissionLevel::Execute);
      assert!(x.specific.contains(&SpecificPermission::Logs));
    }

    // A None row of the user's own doesn't hide a group's Write.
    let combined = combine_permission_rows([
      row(group(), "y", PermissionLevel::Write, &[]),
      row(user(), "y", PermissionLevel::None, &[]),
      row(user(), "z", PermissionLevel::Read, &[]),
    ]);
    assert_eq!(combined["y"].level, PermissionLevel::Write);
    assert_eq!(combined["z"].level, PermissionLevel::Read);
    assert_eq!(combined.len(), 2);
  }
}
