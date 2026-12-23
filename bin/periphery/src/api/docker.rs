use anyhow::Context;
use command::{CommandOptions, run_komodo_standard_command};
use komodo_client::entities::{
  docker::{
    image::{Image, ImageHistoryResponseItem},
    network::Network,
    volume::Volume,
  },
  update::Log,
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

//

impl Resolve<crate::api::Args> for DeleteImage {
  #[instrument(
    "DeleteImage",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
      image = self.name,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = format!("docker image rm -- {}", self.name);
    Ok(
      run_komodo_standard_command(
        "Delete Image",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}

//

impl Resolve<crate::api::Args> for PruneImages {
  #[instrument(
    "PruneImages",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = String::from("docker image prune -a -f");
    Ok(
      run_komodo_standard_command(
        "Prune Images",
        command,
        CommandOptions::default(),
      )
      .await,
    )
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

//

impl Resolve<crate::api::Args> for CreateNetwork {
  #[instrument(
    "CreateNetwork",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
      network = self.name,
      driver = self.driver,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let CreateNetwork { name, driver } = self;
    let driver = match driver {
      Some(driver) => format!(" -d {driver}"),
      None => String::new(),
    };
    let command = format!("docker network create{driver} -- {name}");
    Ok(
      run_komodo_standard_command(
        "Create Network",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}

//

impl Resolve<crate::api::Args> for DeleteNetwork {
  #[instrument(
    "DeleteNetwork",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
      network = self.name,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = format!("docker network rm -- {}", self.name);
    Ok(
      run_komodo_standard_command(
        "Delete Network",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}

//

impl Resolve<crate::api::Args> for PruneNetworks {
  #[instrument(
    "PruneNetworks",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = String::from("docker network prune -f");
    Ok(
      run_komodo_standard_command(
        "Prune Networks",
        command,
        CommandOptions::default(),
      )
      .await,
    )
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

//

impl Resolve<crate::api::Args> for DeleteVolume {
  #[instrument(
    "DeleteVolume",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
      volume = self.name,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = format!("docker volume rm -- {}", self.name);
    Ok(
      run_komodo_standard_command(
        "Delete Volume",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}

//

impl Resolve<crate::api::Args> for PruneVolumes {
  #[instrument(
    "PruneVolumes",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = String::from("docker volume prune -a -f");
    Ok(
      run_komodo_standard_command(
        "Prune Volumes",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}

// ===========
// BUILD CACHE
// ===========

impl Resolve<crate::api::Args> for PruneBuilders {
  #[instrument(
    "PruneBuilders",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = String::from("docker builder prune -a -f");
    Ok(
      run_komodo_standard_command(
        "Prune Builders",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}

//

impl Resolve<crate::api::Args> for PruneBuildx {
  #[instrument(
    "PruneBuildx",
    skip_all,
    fields(
      id = args.id.to_string(),
      core = args.core,
    )
  )]
  async fn resolve(
    self,
    args: &crate::api::Args,
  ) -> anyhow::Result<Log> {
    let command = String::from("docker buildx prune -a -f");
    Ok(
      run_komodo_standard_command(
        "Prune Buildx",
        command,
        CommandOptions::default(),
      )
      .await,
    )
  }
}
