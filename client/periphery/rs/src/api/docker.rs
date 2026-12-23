use komodo_client::entities::docker::{
  image::{Image, ImageHistoryResponseItem},
  network::Network,
  volume::Volume,
};
use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};

// =====
// IMAGE
// =====

#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[response(Image)]
#[error(anyhow::Error)]
pub struct InspectImage {
  pub name: String,
}

//

#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[response(Vec<ImageHistoryResponseItem>)]
#[error(anyhow::Error)]
pub struct ImageHistory {
  pub name: String,
}

// =======
// NETWORK
// =======

#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(Network)]
#[error(anyhow::Error)]
pub struct InspectNetwork {
  pub name: String,
}

// ======
// VOLUME
// ======

#[derive(Debug, Clone, Serialize, Deserialize, Resolve)]
#[response(Volume)]
#[error(anyhow::Error)]
pub struct InspectVolume {
  pub name: String,
}
