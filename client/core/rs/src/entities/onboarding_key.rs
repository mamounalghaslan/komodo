use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use super::I64;

/// An public key used to authenticate new Periphery -> Core connections
/// to join Komodo as a newly created Server.
///
/// Server onboarding keys correspond to private / public key pairs.
/// While the public key is stored, the private key will only be returned to the user.
/// The private key will not be stored or available afterwards.
///
/// A key adds one Server, and expires a day after it was made. An
/// agent which has its Server connects with a key of its own.
///
/// A key made by v2.4 may have more fields on the database: `tags`,
/// `copy_server` and `privileged`. They are ignored: every key
/// allows creating Servers, and nothing on an existing one.
#[typeshare]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
  feature = "mongo",
  derive(mongo_indexed::derive::MongoIndexed)
)]
pub struct OnboardingKey {
  /// Unique public key associated the creation private key.
  #[cfg_attr(feature = "mongo", unique_index)]
  pub public_key: String,

  /// The fingerprint of the post-quantum (ML-DSA-65) key of the
  /// private key, when it has one: a key Komodo generated from v2.4
  /// on.
  /// A login with the onboarding key has to prove it too, which
  /// takes Periphery v2.4 or newer. Empty for a key without one:
  /// the X25519 key alone is accepted.
  #[serde(default)]
  pub post_quantum: String,

  /// Whether the key can still add a Server. Switched off by its use.
  // Checked on the key found by `public_key`, not queried.
  #[serde(default)]
  pub enabled: bool,

  /// Expiry of the key, a unix timestamp in milliseconds. A key made
  /// by v2.4 may have 0, which meant never: it adds no Server.
  // Checked on the key found by `public_key`, not queried.
  #[serde(default)]
  pub expires: I64,

  /// The name of the key
  #[serde(default)]
  pub name: String,

  /// The id of the [Server](crate::entities::server::Server) added
  /// with this key (several for a key used in v2.4).
  #[serde(default)]
  pub onboarded: Vec<String>,

  /// Timestamp of key creation
  #[serde(default)]
  pub created_at: I64,
}
