use anyhow::{Context, anyhow};
use bollard::Docker;
use command::{CommandOptions, run_standard_command};
use komodo_client::entities::{TerminationSignal, docker::*};
use shell_escape::unix::escape;

pub mod compose;
pub mod image;
pub mod stats;

mod container;
pub use container::COMPOSE_PROJECT_LABEL;
mod network;
mod volume;

pub struct DockerClient {
  docker: Docker,
}

impl DockerClient {
  pub fn connect() -> anyhow::Result<DockerClient> {
    let docker = Docker::connect_with_defaults()
      .context("Failed to connect to docker api. Docker monitoring won't work and will return empty results.")?;
    Ok(DockerClient { docker })
  }
}

/// Checks a container / volume / network name which a request puts
/// into a bollard url path, before it does.
///
/// bollard up to 0.21 put it there as is (`/containers/{name}/json`),
/// so a name holding `/`, `?`, `#` or `%`, or a `.` / `..` segment,
/// pointed the request at another GET endpoint of the Docker API
/// (`../swarm`, `x/archive?path=...#`). bollard 0.22 percent-encodes
/// the name as one path segment and refuses a `.` / `..` segment
/// itself, so this check is a second line now. It stays to refuse
/// such a name before any request, with an error which names the
/// kind of object, and to keep the guard if a later bollard changes
/// its escaping. Docker accepts none of these characters in these
/// names, so no real one is refused. Image names are not checked
/// here: they hold `/`.
fn url_path_name<'a>(
  kind: &str,
  name: &'a str,
) -> anyhow::Result<&'a str> {
  if name.is_empty()
    || name == "."
    || name == ".."
    || name.contains(['/', '?', '#', '%'])
  {
    return Err(anyhow!(
      "Invalid {kind} name {name:?}: Docker {kind} names hold no '/', '?', '#' or '%'"
    ));
  }
  Ok(name)
}

/// Returns whether login was actually performed.
#[instrument("DockerLogin", skip(registry_token))]
pub async fn docker_login(
  domain: &str,
  account: &str,
  // For local token override from core.
  registry_token: Option<&str>,
) -> anyhow::Result<bool> {
  if domain.is_empty() || account.is_empty() {
    return Ok(false);
  }

  let registry_token = match registry_token {
    Some(token) => token,
    None => crate::helpers::registry_token(domain, account)?,
  };

  // The token is written to the child's stdin rather than interpolated into
  // the command, so it never reaches the process arguments, where any user
  // on the host could read it out of `ps`. This runs without a shell, and
  // `--` keeps a domain beginning with `-` from being parsed as a flag.
  let log = run_standard_command(
    &format!(
      "docker login --username {} --password-stdin -- {}",
      escape(account.into()),
      escape(domain.into()),
    ),
    CommandOptions::default().stdin(registry_token),
  )
  .await;

  if log.success() {
    return Ok(true);
  }

  let mut e = anyhow!("End of trace");
  for line in
    log.stderr.split('\n').filter(|line| !line.is_empty()).rev()
  {
    e = e.context(line.to_string());
  }
  for line in
    log.stdout.split('\n').filter(|line| !line.is_empty()).rev()
  {
    e = e.context(line.to_string());
  }
  Err(e.context(format!("Registry {domain} login error")))
}

pub fn stop_container_command(
  container_name: &str,
  signal: Option<TerminationSignal>,
  time: Option<i32>,
) -> String {
  let signal = signal
    .map(|signal| format!(" --signal {signal}"))
    .unwrap_or_default();
  let time = time
    .map(|time| format!(" --time {time}"))
    .unwrap_or_default();
  // `--` so a name beginning with `-` is not parsed as a flag.
  format!("docker stop{signal}{time} -- {container_name}")
}

fn convert_object_version(
  version: bollard::models::ObjectVersion,
) -> ObjectVersion {
  ObjectVersion {
    index: version.index,
  }
}

fn convert_mount(mount: bollard::models::Mount) -> Mount {
  Mount {
    target: mount.target,
    source: mount.source,
    typ: mount.typ.map(convert_mount_type).unwrap_or_default(),
    read_only: mount.read_only,
    consistency: mount.consistency,
    bind_options: mount.bind_options.map(|options| {
      MountBindOptions {
        propagation: options
          .propagation
          .map(convert_mount_propogation)
          .unwrap_or_default(),
        non_recursive: options.non_recursive,
        create_mountpoint: options.create_mountpoint,
        read_only_non_recursive: options.read_only_non_recursive,
        read_only_force_recursive: options.read_only_force_recursive,
      }
    }),
    volume_options: mount.volume_options.map(|options| {
      MountVolumeOptions {
        no_copy: options.no_copy,
        labels: options.labels.unwrap_or_default(),
        driver_config: options.driver_config.map(|config| {
          MountVolumeOptionsDriverConfig {
            name: config.name,
            options: config.options.unwrap_or_default(),
          }
        }),
        subpath: options.subpath,
      }
    }),
    tmpfs_options: mount.tmpfs_options.map(|options| {
      MountTmpfsOptions {
        size_bytes: options.size_bytes,
        mode: options.mode,
      }
    }),
  }
}

fn convert_mount_type(typ: bollard::config::MountType) -> MountType {
  match typ {
    bollard::config::MountType::BIND => MountType::Bind,
    bollard::config::MountType::VOLUME => MountType::Volume,
    bollard::config::MountType::IMAGE => MountType::Image,
    bollard::config::MountType::TMPFS => MountType::Tmpfs,
    bollard::config::MountType::NPIPE => MountType::Npipe,
    bollard::config::MountType::CLUSTER => MountType::Cluster,
  }
}

fn convert_mount_propogation(
  propogation: bollard::config::MountBindOptionsPropagationEnum,
) -> MountBindOptionsPropagationEnum {
  match propogation {
    bollard::config::MountBindOptionsPropagationEnum::EMPTY => {
      MountBindOptionsPropagationEnum::Empty
    }
    bollard::config::MountBindOptionsPropagationEnum::PRIVATE => {
      MountBindOptionsPropagationEnum::Private
    }
    bollard::config::MountBindOptionsPropagationEnum::RPRIVATE => {
      MountBindOptionsPropagationEnum::Rprivate
    }
    bollard::config::MountBindOptionsPropagationEnum::SHARED => {
      MountBindOptionsPropagationEnum::Shared
    }
    bollard::config::MountBindOptionsPropagationEnum::RSHARED => {
      MountBindOptionsPropagationEnum::Rshared
    }
    bollard::config::MountBindOptionsPropagationEnum::SLAVE => {
      MountBindOptionsPropagationEnum::Slave
    }
    bollard::config::MountBindOptionsPropagationEnum::RSLAVE => {
      MountBindOptionsPropagationEnum::Rslave
    }
  }
}

fn convert_health_config(
  config: bollard::models::HealthConfig,
) -> HealthConfig {
  HealthConfig {
    test: config.test.unwrap_or_default(),
    interval: config.interval,
    timeout: config.timeout,
    retries: config.retries,
    start_period: config.start_period,
    start_interval: config.start_interval,
  }
}

fn convert_resources_ulimits(
  ulimit: bollard::models::ResourcesUlimits,
) -> ResourcesUlimits {
  ResourcesUlimits {
    name: ulimit.name,
    soft: ulimit.soft,
    hard: ulimit.hard,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn url_path_names_stay_one_path_segment() {
    for valid in [
      "web",
      "komodo-core-1",
      "my_app.v2",
      "4f6c1a2b3c4d",
      "bridge",
      "docker_gwbridge",
      "stack_db-data",
      "x1abcdefghij",
      "node.example.com",
    ] {
      assert_eq!(url_path_name("container", valid).unwrap(), valid);
    }
    for invalid in [
      "",
      ".",
      "..",
      "../swarm",
      "x/archive?path=/etc/shadow#",
      "web?size=1",
      "web#",
      "%2e%2e",
      "/web",
    ] {
      assert!(
        url_path_name("container", invalid).is_err(),
        "{invalid}"
      );
    }
  }

  /// Every inspect which puts a name into the url path refuses one
  /// which would leave its path segment, before any request: the
  /// client here points at a plain file, not a Docker socket, so a
  /// request made would fail with a connection error instead.
  #[tokio::test]
  async fn inspects_refuse_names_leaving_the_path_segment() {
    let socket = std::env::temp_dir().join(format!(
      "komodo-not-a-docker-socket-{}",
      std::process::id()
    ));
    std::fs::write(&socket, "").unwrap();
    let client = DockerClient {
      docker: Docker::connect_with_socket(
        socket.to_str().unwrap(),
        1,
        bollard::API_DEFAULT_VERSION,
      )
      .unwrap(),
    };
    let name = "../swarm";
    let errors = [
      client
        .inspect_container(name)
        .await
        .map(|_| ())
        .unwrap_err(),
      client.inspect_volume(name).await.map(|_| ()).unwrap_err(),
      client.inspect_network(name).await.map(|_| ()).unwrap_err(),
    ];
    for e in errors {
      assert!(format!("{e:#}").contains("Invalid"), "{e:#}");
    }
    // A valid name does reach the (not a) socket.
    let e = client.inspect_container("web").await.unwrap_err();
    assert!(!format!("{e:#}").contains("Invalid"), "{e:#}");
    let _ = std::fs::remove_file(&socket);
  }
}
