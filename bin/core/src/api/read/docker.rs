use std::cmp;

use anyhow::Context as _;
use komodo_client::{
  api::read::*,
  entities::{
    docker::{
      DockerLists,
      container::{
        Container, ContainerListItem, ContainerSortBy,
        ContainerStateStatusEnum,
      },
      image::{Image, ImageHistoryResponseItem, ServerImageListItem},
      network::Network,
      volume::{ServerVolumeListItem, Volume},
    },
    permission::PermissionLevel,
    server::{Server, ServerQuery},
    update::Log,
    user::User,
  },
};
use mogh_resolver::Resolve;
use periphery_client::api as periphery;

use crate::{
  api::read::{ReadArgs, list_limit},
  helpers::{
    log_search::periphery_log_search_terms,
    periphery_client,
    query::{check_server_reachable, get_all_tags},
    reachable_periphery_client,
  },
  permission::get_check_permissions,
  resource,
  state::server_status_cache,
};

impl Resolve<ReadArgs> for GetContainersSummary {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<GetContainersSummaryResponse> {
    let servers = resource::list_full_for_user::<Server>(
      Default::default(),
      None,
      None,
      user,
      PermissionLevel::Read.into(),
      &[],
    )
    .await
    .context("failed to get servers from db")?;

    let mut res = GetContainersSummaryResponse::default();

    for server in servers {
      let cache = server_status_cache()
        .get_or_insert_default(&server.id)
        .await;

      if let Some(docker) = &cache.docker {
        for container in &docker.containers {
          res.total += 1;
          match container.state {
            ContainerStateStatusEnum::Created
            | ContainerStateStatusEnum::Paused
            | ContainerStateStatusEnum::Exited => res.stopped += 1,
            ContainerStateStatusEnum::Running
              if container.is_unhealthy() =>
            {
              res.unhealthy += 1
            }
            ContainerStateStatusEnum::Running => res.running += 1,
            ContainerStateStatusEnum::Empty => res.unknown += 1,
            _ => res.unhealthy += 1,
          }
        }
      }
    }

    Ok(res)
  }
}

impl Resolve<ReadArgs> for ListAllContainers {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListAllContainersResponse> {
    let all_tags = if self.tags.is_empty() {
      vec![]
    } else {
      get_all_tags(None).await?
    };
    let servers = resource::list_for_user::<Server>(
      ServerQuery::builder()
        .names(self.servers.clone())
        .tags(self.tags)
        .build(),
      None,
      None,
      user,
      PermissionLevel::Read.into(),
      &all_tags,
    )
    .await?;

    let mut containers = Vec::<ContainerListItem>::new();
    let limit = list_limit(self.limit);
    // Match terms case insensitively.
    let terms = self
      .terms
      .iter()
      .map(|term| term.to_lowercase())
      .collect::<Vec<_>>();

    for server in servers {
      let cache = server_status_cache()
        .get_or_insert_default(&server.id)
        .await;
      let Some(docker) = &cache.docker else {
        continue;
      };
      containers.extend(
        docker
          .containers
          .iter()
          .filter(|container| {
            // Apply state filter if defined.
            (self.state.is_empty() || self.state.contains(&container.state)) &&
            // Apply terms filter if defined
            (terms.is_empty()
              // Match when all terms contained within a name.
              || {
                let name = container.name.to_lowercase();
                terms.iter().all(|term| name.contains(term))
              })
          })
          .cloned(),
      );
    }

    // The containers all come from the in memory status cache,
    // so all matching containers are collected and sorted
    // before applying pagination.
    let compare = |a: &ContainerListItem, b: &ContainerListItem| {
      match self.sort_by {
        ContainerSortBy::Name => a.name.cmp(&b.name),
        ContainerSortBy::Server => a.server_name.cmp(&b.server_name),
        ContainerSortBy::State => a.state.cmp(&b.state),
        ContainerSortBy::Image => a.image.cmp(&b.image),
        ContainerSortBy::Networks => {
          a.networks.first().cmp(&b.networks.first())
        }
        ContainerSortBy::Ports => a
          .ports
          .first()
          .map(|port| port.private_port)
          .cmp(&b.ports.first().map(|port| port.private_port)),
        ContainerSortBy::Volumes => {
          a.volumes.first().cmp(&b.volumes.first())
        }
      }
      // Fall back to name based sorting for equal sort keys.
      // Inside `compare`, so descending sorts are fully descending,
      // matching the List<Resource> apis.
      .then_with(|| a.name.cmp(&b.name))
    };
    if self.sort_desc {
      containers.sort_by(|a, b| compare(b, a));
    } else {
      containers.sort_by(|a, b| compare(a, b));
    }

    let skip = limit.saturating_mul(self.page) as usize;
    let take = if limit == 0 {
      usize::MAX
    } else {
      limit as usize
    };
    Ok(containers.into_iter().skip(skip).take(take).collect())
  }
}

impl Resolve<ReadArgs> for ListContainers {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListContainersResponse> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let cache = server_status_cache()
      .get_or_insert_default(&server.id)
      .await;
    if let Some(docker) = &cache.docker {
      Ok(docker.containers.clone())
    } else {
      Ok(Vec::new())
    }
  }
}

impl Resolve<ReadArgs> for InspectContainer {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Container> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.inspect(),
    )
    .await?;
    check_server_reachable(&server, "inspect container").await?;
    let res = periphery_client(&server)
      .await?
      .request(periphery::container::InspectContainer {
        name: self.container,
      })
      .await?;
    // Masked without Write on the Server.
    Ok(
      resource::contents::inspect_for_user::<Server, _>(
        res, user, &server.id,
      )
      .await?,
    )
  }
}

const MAX_LOG_LENGTH: u64 = 5000;

impl Resolve<ReadArgs> for GetContainerLog {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Log> {
    let GetContainerLog {
      server,
      container,
      tail,
      timestamps,
    } = self;
    let server = get_check_permissions::<Server>(
      &server,
      user,
      PermissionLevel::Read.logs(),
    )
    .await?;
    let res =
      reachable_periphery_client(&server, "get container log")
        .await?
        .request(periphery::container::GetContainerLog {
          name: container,
          tail: cmp::min(tail, MAX_LOG_LENGTH),
          timestamps,
        })
        .await
        .context("failed at call to periphery")?;
    Ok(res)
  }
}

impl Resolve<ReadArgs> for SearchContainerLog {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Log> {
    let SearchContainerLog {
      server,
      container,
      terms,
      combinator,
      invert,
      timestamps,
    } = self;
    let terms = periphery_log_search_terms(terms, combinator);
    let server = get_check_permissions::<Server>(
      &server,
      user,
      PermissionLevel::Read.logs(),
    )
    .await?;
    let res =
      reachable_periphery_client(&server, "search container log")
        .await?
        .request(periphery::container::GetContainerLogSearch {
          name: container,
          terms,
          combinator,
          invert,
          timestamps,
        })
        .await
        .context("failed at call to periphery")?;
    Ok(res)
  }
}

impl Resolve<ReadArgs> for ListComposeProjects {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListComposeProjectsResponse> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let cache = server_status_cache()
      .get_or_insert_default(&server.id)
      .await;
    if let Some(docker) = &cache.docker {
      Ok(docker.projects.clone())
    } else {
      Ok(Vec::new())
    }
  }
}

impl Resolve<ReadArgs> for ListNetworks {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListNetworksResponse> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let cache = server_status_cache()
      .get_or_insert_default(&server.id)
      .await;
    if let Some(docker) = &cache.docker {
      Ok(docker.networks.clone())
    } else {
      Ok(Vec::new())
    }
  }
}

impl Resolve<ReadArgs> for InspectNetwork {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Network> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.inspect(),
    )
    .await?;
    check_server_reachable(&server, "inspect network").await?;
    let res = periphery_client(&server)
      .await?
      .request(periphery::docker::InspectNetwork {
        name: self.network,
      })
      .await?;
    // Masked without Write on the Server.
    Ok(
      resource::contents::inspect_for_user::<Server, _>(
        res, user, &server.id,
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListImages {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListImagesResponse> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let cache = server_status_cache()
      .get_or_insert_default(&server.id)
      .await;
    if let Some(docker) = &cache.docker {
      Ok(docker.images.clone())
    } else {
      Ok(Vec::new())
    }
  }
}

/// The names of the `containers` which use something, stopped ones
/// too.
fn used_by(
  containers: &[ContainerListItem],
  uses: impl Fn(&ContainerListItem) -> bool,
) -> Vec<String> {
  containers
    .iter()
    .filter(|container| uses(container))
    .map(|container| container.name.clone())
    .collect()
}

/// What `items` makes of the Docker lists of each Server the user can
/// read. A Server which can't be reached has none.
async fn from_all_servers<T>(
  user: &User,
  items: impl Fn(&Server, &DockerLists) -> Vec<T>,
) -> anyhow::Result<Vec<T>> {
  let servers = resource::list_full_for_user::<Server>(
    Default::default(),
    None,
    None,
    user,
    PermissionLevel::Read.into(),
    &[],
  )
  .await
  .context("failed to get servers from db")?;
  let mut all = Vec::new();
  for server in servers {
    let cache = server_status_cache()
      .get_or_insert_default(&server.id)
      .await;
    if let Some(docker) = &cache.docker {
      all.extend(items(&server, docker));
    }
  }
  Ok(all)
}

impl Resolve<ReadArgs> for ListAllImages {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListAllImagesResponse> {
    Ok(from_all_servers(user, server_images).await?)
  }
}

fn server_images(
  server: &Server,
  docker: &DockerLists,
) -> Vec<ServerImageListItem> {
  docker
    .images
    .iter()
    .cloned()
    .map(|image| ServerImageListItem {
      server_id: server.id.clone(),
      server_name: server.name.clone(),
      used_by: used_by(&docker.containers, |container| {
        container.image_id.as_ref() == Some(&image.id)
      }),
      id: image.id,
      parent_id: image.parent_id,
      name: image.name,
      tags: image.tags,
      digests: image.digests,
      created: image.created,
      size: image.size,
      in_use: image.in_use,
    })
    .collect()
}

impl Resolve<ReadArgs> for InspectImage {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Image> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.inspect(),
    )
    .await?;
    check_server_reachable(&server, "inspect image").await?;
    let res = periphery_client(&server)
      .await?
      .request(periphery::docker::InspectImage { name: self.image })
      .await?;
    // Masked without Write on the Server.
    Ok(
      resource::contents::inspect_for_user::<Server, _>(
        res, user, &server.id,
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListImageHistory {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Vec<ImageHistoryResponseItem>> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.inspect(),
    )
    .await?;
    check_server_reachable(&server, "get image history").await?;
    let res = periphery_client(&server)
      .await?
      .request(periphery::docker::ImageHistory { name: self.image })
      .await?;
    // Masked without Write on the Server.
    Ok(
      resource::contents::inspect_for_user::<Server, _>(
        res, user, &server.id,
      )
      .await?,
    )
  }
}

impl Resolve<ReadArgs> for ListVolumes {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListVolumesResponse> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.into(),
    )
    .await?;
    let cache = server_status_cache()
      .get_or_insert_default(&server.id)
      .await;
    if let Some(docker) = &cache.docker {
      Ok(docker.volumes.clone())
    } else {
      Ok(Vec::new())
    }
  }
}

impl Resolve<ReadArgs> for ListAllVolumes {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListAllVolumesResponse> {
    Ok(from_all_servers(user, server_volumes).await?)
  }
}

fn server_volumes(
  server: &Server,
  docker: &DockerLists,
) -> Vec<ServerVolumeListItem> {
  docker
    .volumes
    .iter()
    .cloned()
    .map(|volume| ServerVolumeListItem {
      server_id: server.id.clone(),
      server_name: server.name.clone(),
      used_by: used_by(&docker.containers, |container| {
        container.volumes.contains(&volume.name)
      }),
      name: volume.name,
      driver: volume.driver,
      mountpoint: volume.mountpoint,
      created: volume.created,
      scope: volume.scope,
      size: volume.size,
      in_use: volume.in_use,
    })
    .collect()
}

impl Resolve<ReadArgs> for InspectVolume {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<Volume> {
    let server = get_check_permissions::<Server>(
      &self.server,
      user,
      PermissionLevel::Read.inspect(),
    )
    .await?;
    check_server_reachable(&server, "inspect volume").await?;
    let res = periphery_client(&server)
      .await?
      .request(periphery::docker::InspectVolume { name: self.volume })
      .await?;
    // Masked without Write on the Server.
    Ok(
      resource::contents::inspect_for_user::<Server, _>(
        res, user, &server.id,
      )
      .await?,
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// By the image's id, not its name: a container keeps using the
  /// image it was made from when the tag moves on.
  #[test]
  fn images_and_volumes_name_what_uses_them() {
    use komodo_client::entities::docker::{
      image::ImageListItem, volume::VolumeListItem,
    };
    let server = Server {
      id: String::from("s"),
      name: String::from("web-1"),
      ..Default::default()
    };
    let container = |name: &str, image: &str| ContainerListItem {
      name: name.to_string(),
      image: Some(String::from("app:1")),
      image_id: Some(image.to_string()),
      volumes: vec![String::from("data")],
      ..Default::default()
    };
    let image = |id: &str| ImageListItem {
      id: id.to_string(),
      name: String::from("app:1"),
      size: 5,
      ..Default::default()
    };
    let volume = |name: &str| VolumeListItem {
      name: name.to_string(),
      ..Default::default()
    };
    let docker = DockerLists {
      containers: vec![container("a", "old"), container("b", "new")],
      images: vec![image("old"), image("unused")],
      volumes: vec![volume("data"), volume("other")],
      ..Default::default()
    };
    let images = server_images(&server, &docker);
    assert_eq!(images[0].used_by, ["a"]);
    assert_eq!(images[1].used_by, Vec::<String>::new());
    assert_eq!(
      (images[0].server_id.as_str(), images[0].server_name.as_str()),
      ("s", "web-1")
    );
    assert_eq!((images[0].id.as_str(), images[0].size), ("old", 5));
    let volumes = server_volumes(&server, &docker);
    assert_eq!(volumes[0].used_by, ["a", "b"]);
    assert_eq!(volumes[1].used_by, Vec::<String>::new());
  }
}
