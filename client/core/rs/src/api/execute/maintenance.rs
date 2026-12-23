use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::entities::update::Update;

use super::KomodoExecuteRequest;

//

/// Backs up the Komodo Core database to compressed jsonl files.
/// Response: [Update].
///
/// Mount a folder to `/backups`, and Core will use it to create
/// timestamped database dumps, which can be restored with
/// `core restore` on the Core server.
///
/// See `docsite/docs/backup-and-restore.md`.
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct BackupCoreDatabase {}

//

/// Rotates all connected Server keys.
/// Response: [Update].
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct RotateAllServerKeys {}

//

/// Rotates the Core private key, in two phases: every
/// reachable Server's Periphery first accepts Core's next public key
/// too, then Core switches to it, and the Peripheries drop the
/// previous one. A reachable Server which can't take the next key (an
/// error, or a Periphery older than Core) aborts the rotation: Core
/// keeps its key. A Core restart at any point leaves every Periphery
/// able to log in.
/// Response: [Update].
///
/// If any Server is `NotOk`, this will fail before anything changes.
/// To proceed anyways, pass `force: true`: the Servers not reached are
/// named in the Update, their Peripheries need the new key by hand.
#[typeshare]
#[derive(
  Debug, Clone, PartialEq, Serialize, Deserialize, Resolve,
)]
#[empty_traits(KomodoExecuteRequest)]
#[response(Update)]
#[error(mogh_error::Error)]
pub struct RotateCoreKeys {
  /// Force the rotation to proceed even if a Server is `NotOk`.
  /// The Core Public Key in Periphery config may have to be updated manually.
  #[serde(default)]
  pub force: bool,
}
