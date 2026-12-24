//! At-rest encryption of the secrets Core stores in the database.
//!
//! Secrets are envelope encrypted under the one configured
//! `encryption_key`, and the stored form names that key by id
//! (`enc:v1:<key id>:<envelope>`). So after a change of the key (the
//! previous keys: `last_encryption_key`, or the key a rotation of 2.4
//! kept beside the key file) it shows which values still need
//! rewrapping, and a value under a key which is not configured is
//! reported by id rather than failing as garbage.
//!
//! - `format`: the stored form, key ids, seal / open / rewrap
//!   ([EncryptionKeys]), as text and as bytes ([SealedBytes]).
//! - [fields]: the encrypted fields and their associated data.
//! - `sweep`: census and migration of the stored values
//!   ([census], [sweep()]).
//! - [updates]: the texts of the Updates, which are sealed together
//!   per Update (compressed, as bytes: `sealed`), and on each start
//!   rewrapped from a previous key and sealed from their own places
//!   ([updates::seal_updates]).
//! - [pin]: how both pin a value as read in a write's
//!   compare-and-swap filter, small whatever the value's size.

pub mod fields;
mod format;
pub mod pin;
mod sweep;
pub mod updates;

pub use fields::FieldId;
pub use format::*;
pub use sweep::*;
