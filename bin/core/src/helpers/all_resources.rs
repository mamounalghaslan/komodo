use std::collections::HashMap;

use komodo_client::entities::{
  ResourceTarget, alerter::Alerter, build::Build, builder::Builder,
  deployment::Deployment, repo::Repo, resource::Resource,
  server::Server, stack::Stack, swarm::Swarm,
};

#[derive(Debug, Default)]
pub struct AllResourcesById {
  pub swarms: HashMap<String, Swarm>,
  pub servers: HashMap<String, Server>,
  pub deployments: HashMap<String, Deployment>,
  pub stacks: HashMap<String, Stack>,
  pub builds: HashMap<String, Build>,
  pub repos: HashMap<String, Repo>,
  pub builders: HashMap<String, Builder>,
  pub alerters: HashMap<String, Alerter>,
}

impl AllResourcesById {
  /// Loads every resource, the collections concurrently.
  pub async fn load() -> anyhow::Result<Self> {
    use crate::resource::get_id_to_resource_map as load;
    let id_to_tags = &HashMap::new();
    let match_tags = &[];
    let (
      swarms,
      servers,
      deployments,
      stacks,
      builds,
      repos,
      builders,
      alerters,
    ) = tokio::try_join!(
      load::<Swarm>(id_to_tags, match_tags),
      load::<Server>(id_to_tags, match_tags),
      load::<Deployment>(id_to_tags, match_tags),
      load::<Stack>(id_to_tags, match_tags),
      load::<Build>(id_to_tags, match_tags),
      load::<Repo>(id_to_tags, match_tags),
      load::<Builder>(id_to_tags, match_tags),
      load::<Alerter>(id_to_tags, match_tags),
    )?;
    Ok(Self {
      swarms,
      servers,
      deployments,
      stacks,
      builds,
      repos,
      builders,
      alerters,
    })
  }
  /// The name of the resource `target` points to, if it exists.
  pub fn name_of(&self, target: &ResourceTarget) -> Option<&str> {
    fn name<'a, C: Default, I: Default>(
      resources: &'a HashMap<String, Resource<C, I>>,
      id: &str,
    ) -> Option<&'a str> {
      resources.get(id).map(|resource| resource.name.as_str())
    }
    match target {
      ResourceTarget::System(_) | ResourceTarget::Removed { .. } => {
        None
      }
      ResourceTarget::Swarm(id) => name(&self.swarms, id),
      ResourceTarget::Server(id) => name(&self.servers, id),
      ResourceTarget::Stack(id) => name(&self.stacks, id),
      ResourceTarget::Deployment(id) => name(&self.deployments, id),
      ResourceTarget::Build(id) => name(&self.builds, id),
      ResourceTarget::Repo(id) => name(&self.repos, id),
      ResourceTarget::Builder(id) => name(&self.builders, id),
      ResourceTarget::Alerter(id) => name(&self.alerters, id),
    }
  }
}
