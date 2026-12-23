use mogh_auth_client::openapi::MoghAuthApi;
use utoipa::OpenApi;

use crate::{
  api::{
    execute::openapi::KomodoExecuteApi, read::openapi::KomodoReadApi,
    write::openapi::KomodoWriteApi,
  },
  entities::user::User,
};

/// The Komodo Core http api, served as the API docs (`/docs`): the
/// request apis, and the endpoint of its own the clients call.
#[derive(OpenApi)]
#[openapi(
  paths(get_user),
  nest(
    (path = "/auth", api = MoghAuthApi),
    (path = "/read", api = KomodoReadApi),
    (path = "/execute", api = KomodoExecuteApi),
    (path = "/write", api = KomodoWriteApi),
  ),
)]
pub struct KomodoApi;

#[utoipa::path(
  get,
  path = "/user",
  description = "Gets the user the request authenticates as (with a jwt, an api key or a signing key).",
  responses(
    (status = 200, description = "The user", body = User),
  ),
)]
pub fn get_user() {}

#[cfg(test)]
mod tests {
  use super::*;

  /// The endpoint the clients call besides the request apis is in
  /// the served API docs, with its answer.
  #[test]
  fn the_user_endpoint_is_documented() {
    let api = serde_json::to_value(KomodoApi::openapi()).unwrap();
    let paths = &api["paths"];
    let user = &paths["/user"]["get"];
    assert_eq!(
      user["responses"]["200"]["content"]["application/json"]["schema"]
        ["$ref"],
      "#/components/schemas/User",
      "{user:#}"
    );
    // The schema it names is in the document.
    let schemas = &api["components"]["schemas"];
    assert!(schemas["User"].is_object());
    // The nested apis are still there.
    assert!(paths["/read/GetVersion"]["post"].is_object());
  }
}
