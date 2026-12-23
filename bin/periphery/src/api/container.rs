use anyhow::Context;
use komodo_client::entities::{
  docker::container::{Container, ContainerStats},
  update::Log,
};
use mogh_resolver::Resolve;
use periphery_client::api::container::*;

use crate::state::docker_client;

impl Resolve<crate::api::Args> for InspectContainer {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Container> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    client.inspect_container(&self.name).await
  }
}

//

impl Resolve<crate::api::Args> for GetContainerLog {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    Ok(client.container_log(self).await)
  }
}

//

impl Resolve<crate::api::Args> for GetContainerLogSearch {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    Ok(client.search_container_log(self).await)
  }
}

//

impl Resolve<crate::api::Args> for GetContainerStats {
  async fn resolve(
    self,
    _: &crate::api::Args,
  ) -> anyhow::Result<ContainerStats> {
    let client = docker_client().load();
    let client = client
      .iter()
      .next()
      .context("Could not connect to docker client")?;
    client.container_stats(&self.name).await
  }
}
