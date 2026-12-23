use database::mongo_indexed::Document;
use database::mungos::mongodb::bson::Bson;
use indexmap::IndexSet;
use komodo_client::entities::{
  ResourceTarget,
  permission::{
    Permission, PermissionLevel, SpecificPermission, UserTarget,
  },
  server::{Server, ServerState},
  user::User,
};

use crate::{
  connection::PeripheryConnectionArgs, periphery::PeripheryClient,
  state::db_client,
};

pub mod action_state;
pub mod all_resources;
pub mod channel;
pub mod core_key_rotation;
#[cfg(test)]
pub mod index_use;
pub mod inspect;
pub mod log_search;
pub mod maintenance;
pub mod mask;
pub mod prune;
pub mod query;
pub mod refusal;
pub mod status;
pub mod terminal;
pub mod timezone;
pub mod update;
pub mod user;
pub mod validations;

pub async fn periphery_client(
  server: &Server,
) -> anyhow::Result<PeripheryClient> {
  if !server.config.enabled {
    return Err(query::server_unavailable(
      "reach Periphery",
      &server.name,
      ServerState::Disabled,
    ));
  }
  PeripheryClient::new(PeripheryConnectionArgs::from_server(server))
    .await
}

/// [periphery_client] for a request a user makes of a Server:
/// refused with the `409` of [query::server_unavailable] (`what` names
/// the request, eg. "get container log") unless the Server is Ok in
/// the status cache, as the Server list shows it, before any
/// connection is tried (D-K15). A NotOk Server's connection error was
/// a `500`, which a client can't tell from a failure of Core. Core's
/// own polling (the monitor, which turns a Server Ok again) uses
/// [periphery_client], which refuses only a disabled Server.
pub async fn reachable_periphery_client(
  server: &Server,
  what: &str,
) -> anyhow::Result<PeripheryClient> {
  query::check_server_reachable(server, what).await?;
  periphery_client(server).await
}

#[instrument(
  "CreatePermission",
  skip(user),
  fields(
    operator = user.id,
    username = user.username
  )
)]
pub async fn create_permission<T>(
  user: &User,
  target: T,
  level: PermissionLevel,
  specific: IndexSet<SpecificPermission>,
) where
  T: Into<ResourceTarget> + std::fmt::Debug,
{
  // No need to actually create permissions for admins
  if user.admin {
    return;
  }
  let target: ResourceTarget = target.into();
  if let Err(e) = db_client()
    .permissions
    .insert_one(Permission {
      id: Default::default(),
      user_target: UserTarget::User(user.id.clone()),
      resource_target: target.clone(),
      level,
      specific,
    })
    .await
  {
    error!("failed to create permission for {target:?} | {e:#}");
  };
}

/// Flattens a document only one level deep
///
/// eg `{ config: { label: "yes", thing: { field1: "ok", field2: "ok" } } }` ->
/// `{ "config.label": "yes", "config.thing": { field1: "ok", field2: "ok" } }`
pub fn flatten_document(doc: Document) -> Document {
  let mut target = Document::new();

  for (outer_field, bson) in doc {
    if let Bson::Document(doc) = bson {
      for (inner_field, bson) in doc {
        target.insert(format!("{outer_field}.{inner_field}"), bson);
      }
    } else {
      target.insert(outer_field, bson);
    }
  }

  target
}
