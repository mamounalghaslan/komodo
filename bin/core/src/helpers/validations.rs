//! # Input Validation Module
//!
//! This module provides validation functions for user inputs to prevent
//! invalid data from entering the system and improve security.

use crate::config::core_config;

/// Validate passwords: mogh_auth_server's rules (at most 72 bytes,
/// bcrypt ignores the rest) with Core's own minimum,
/// [CoreConfig::min_password_length][komodo_client::entities::config::core::CoreConfig::min_password_length].
/// Usernames are validated with mogh_auth_server's `validations` as
/// they are.
pub fn validate_password(password: &str) -> anyhow::Result<()> {
  mogh_auth_server::validations::validate_password_with_min_length(
    password,
    core_config().min_password_length as usize,
  )
}
