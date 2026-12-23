use anyhow::Context;
use komodo_client::entities::docker::{
  image::{Image, ImageHistoryResponseItem},
  network::Network,
  volume::Volume,
};
use mogh_resolver::Resolve;
use periphery_client::api::docker::*;

use crate::state::docker_client;

// =====
// IMAGE
// =====

impl Resolve<crate::api::Args> for InspectImage {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Image> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    client.inspect_image(&self.name).await
  }
}

//

impl Resolve<crate::api::Args> for ImageHistory {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Vec<ImageHistoryResponseItem>> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    client.image_history(&self.name).await
  }
}

// =======
// NETWORK
// =======

impl Resolve<crate::api::Args> for InspectNetwork {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Network> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    client.inspect_network(&self.name).await
  }
}

// ======
// VOLUME
// ======

impl Resolve<crate::api::Args> for InspectVolume {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Volume> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    client.inspect_volume(&self.name).await
  }
}
