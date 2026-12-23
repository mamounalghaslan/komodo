use std::collections::HashMap;

use komodo_client::entities::{
  ResourceTarget, alerter::Alerter, build::Build, builder::Builder,
  repo::Repo, resource::Resource, server::Server,
};

#[derive(Debug, Default)]
pub struct AllResourcesById {
  pub servers: HashMap<String, Server>,
  pub builds: HashMap<String, Build>,
  pub repos: HashMap<String, Repo>,
  pub builders: HashMap<String, Builder>,
  pub alerters: HashMap<String, Alerter>,
}

impl AllResourcesById {
  /// Loads every resource, the collections concurrently.
  pub async fn load() -> anyhow::Result<Self> {
    use crate::resource::get_id_to_resource_map as load;
    let (servers, builds, repos, builders, alerters) = tokio::try_join!(
      load::<Server>(),
      load::<Build>(),
      load::<Repo>(),
      load::<Builder>(),
      load::<Alerter>(),
    )?;
    Ok(Self {
      servers,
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
      ResourceTarget::Server(id) => name(&self.servers, id),
      ResourceTarget::Build(id) => name(&self.builds, id),
      ResourceTarget::Repo(id) => name(&self.repos, id),
      ResourceTarget::Builder(id) => name(&self.builders, id),
      ResourceTarget::Alerter(id) => name(&self.alerters, id),
    }
  }
}
