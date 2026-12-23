//! # Input Validation Module
//!
//! This module provides validation functions for user inputs to prevent
//! invalid data from entering the system and improve security.

use std::str::FromStr as _;

use database::bson::oid::ObjectId;

use crate::{config::core_config, helpers::status::bad_request};

/// Validate passwords: mogh_auth_server's rules (at most 72 bytes,
/// bcrypt ignores the rest) with Core's own minimum,
/// [CoreConfig::min_password_length][komodo_client::entities::config::core::CoreConfig::min_password_length].
/// Usernames and api key names are validated with mogh_auth_server's
/// `validations` as they are.
pub fn validate_password(password: &str) -> anyhow::Result<()> {
  mogh_auth_server::validations::validate_password_with_min_length(
    password,
    core_config().min_password_length as usize,
  )
}

/// A user group's name, as created or renamed: trimmed, and like a
/// resource name ([check_new_name][crate::resource::check_new_name])
/// neither empty nor an ObjectId, which the group requests' id or
/// name lookups ([id_or_name_filter][crate::helpers::query::id_or_name_filter])
/// would take for an id, so the group could only be named by its
/// real id (`400` otherwise). A group which already has such a name
/// keeps working by its id.
pub fn validated_user_group_name(
  name: &str,
) -> anyhow::Result<String> {
  let name = name.trim();
  if name.is_empty() {
    return Err(bad_request("User group name cannot be empty"));
  }
  if ObjectId::from_str(name).is_ok() {
    return Err(bad_request(
      "User group name cannot be an ObjectId: the user group requests would take it for an id",
    ));
  }
  Ok(name.to_string())
}

#[cfg(test)]
mod tests {
  use super::*;

  /// K2-8: group names are trimmed, and an empty one or one shaped
  /// like an ObjectId is a `400`.
  #[test]
  fn user_group_names_are_trimmed_and_no_ids() {
    assert_eq!(validated_user_group_name(" ops ").unwrap(), "ops");
    assert_eq!(
      validated_user_group_name("Team 5f1d").unwrap(),
      "Team 5f1d"
    );
    for name in [
      "",
      "  ",
      "5f1d7e9a0c3b2a1f4e6d8c7b",
      " 5f1d7e9a0c3b2a1f4e6d8c7b ",
    ] {
      let e = validated_user_group_name(name).unwrap_err();
      assert_eq!(
        crate::helpers::status::marked_status(e.into()).status,
        mogh_error::StatusCode::BAD_REQUEST,
        "{name:?}"
      );
    }
  }
}
