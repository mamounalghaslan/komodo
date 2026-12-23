use anyhow::{Context as _, anyhow};
use komodo_client::{
  api::terminal::InitTerminal,
  entities::{
    permission::PermissionLevel,
    server::Server,
    terminal::{ContainerTerminalMode, Terminal, TerminalTarget},
    user::User,
  },
};
use periphery_client::api;

use crate::{
  helpers::{reachable_periphery_client, status::bad_request},
  periphery::PeripheryClient,
  permission::get_check_permissions,
};

pub async fn setup_target_for_user(
  target: TerminalTarget,
  terminal: Option<String>,
  init: Option<InitTerminal>,
  user: &User,
) -> anyhow::Result<(TerminalTarget, String, PeripheryClient)> {
  match target {
    TerminalTarget::Server { server } => {
      setup_server_target_for_user(
        server.ok_or_else(|| {
          bad_request("Missing 'target.params.server'")
        })?,
        terminal,
        init,
        user,
      )
      .await
    }
    TerminalTarget::Container { server, container } => {
      setup_container_target_for_user(
        server, container, terminal, init, user,
      )
      .await
    }
  }
}

async fn setup_server_target_for_user(
  server: String,
  terminal: Option<String>,
  init: Option<InitTerminal>,
  user: &User,
) -> anyhow::Result<(TerminalTarget, String, PeripheryClient)> {
  let server = get_check_permissions::<Server>(
    &server,
    user,
    PermissionLevel::Read.terminal(),
  )
  .await?;

  let terminal = terminal.unwrap_or_else(|| {
    init
      .as_ref()
      .and_then(|init| init.command.clone())
      .unwrap_or_else(|| String::from("term"))
  });

  let periphery =
    reachable_periphery_client(&server, "open a terminal").await?;

  if let Some(init) = init {
    periphery
      .request(api::terminal::CreateServerTerminal {
        name: Some(terminal.clone()),
        command: init.command,
        recreate: init.recreate,
      })
      .await
      .context("Failed to create Server Terminal on Periphery")?;
  }

  Ok((
    TerminalTarget::Server {
      server: Some(server.id),
    },
    terminal,
    periphery,
  ))
}

async fn setup_container_target_for_user(
  server: String,
  container: String,
  terminal: Option<String>,
  init: Option<InitTerminal>,
  user: &User,
) -> anyhow::Result<(TerminalTarget, String, PeripheryClient)> {
  let server = get_check_permissions::<Server>(
    &server,
    user,
    PermissionLevel::Read.terminal(),
  )
  .await?;

  let terminal = default_container_terminal_name(
    terminal,
    &container,
    init.as_ref(),
  );

  let periphery =
    reachable_periphery_client(&server, "open a terminal").await?;

  let target = TerminalTarget::Container {
    server: server.id,
    container: container.clone(),
  };

  if let Some(init) = init {
    create_container_terminal_inner(
      target.clone(),
      container,
      Some(terminal.clone()),
      init,
      &periphery,
    )
    .await?;
  }

  Ok((target, terminal, periphery))
}

/// Checks the user still has terminal permission on a target
/// resolved by [setup_target_for_user], for a terminal kept open.
pub async fn check_target_permission(
  target: &TerminalTarget,
  user: &User,
) -> anyhow::Result<()> {
  let required = PermissionLevel::Read.terminal();
  match target {
    TerminalTarget::Server {
      server: Some(server),
    }
    | TerminalTarget::Container { server, .. } => {
      get_check_permissions::<Server>(server, user, required).await?;
    }
    TerminalTarget::Server { server: None } => {
      return Err(anyhow!("Missing 'target.params.server'"));
    }
  }
  Ok(())
}

/// The Server holding the terminals of `target`, and the target by
/// the ids of what it names ([target_by_id]), after the terminal
/// permission check: what DeleteTerminal and ListTerminals address
/// existing terminals by.
pub async fn terminal_host(
  target: TerminalTarget,
  user: &User,
) -> anyhow::Result<(TerminalTarget, Server)> {
  match &target {
    TerminalTarget::Server { server: None } => {
      Err(bad_request("Missing 'target.params.server'"))
    }
    TerminalTarget::Server {
      server: Some(server),
    }
    | TerminalTarget::Container { server, .. } => {
      let server = get_check_permissions::<Server>(
        server,
        user,
        PermissionLevel::Read.terminal(),
      )
      .await?;
      Ok((target_by_id(target, server.id.clone()), server))
    }
  }
}

fn default_container_terminal_name(
  terminal: Option<String>,
  container: &str,
  init: Option<&InitTerminal>,
) -> String {
  terminal.unwrap_or_else(|| {
    init
      .as_ref()
      .map(|init| {
        init.command.clone().unwrap_or_else(|| {
          init.mode.unwrap_or_default().as_ref().to_string()
        })
      })
      .unwrap_or_else(|| container.to_string())
  })
}

/// Creates a container terminal named `name` on Periphery, keyed by
/// `target`: the target as resolved for the request (by the id of the
/// Server, as [target_by_id] gives it), never the request's own, which
/// may name it. Connecting, listing
/// and deleting address a terminal by the ids, so a terminal keyed by
/// a name could never be found again.
pub async fn create_container_terminal_inner(
  target: TerminalTarget,
  container: String,
  name: Option<String>,
  init: InitTerminal,
  periphery: &PeripheryClient,
) -> anyhow::Result<Terminal> {
  match container_terminal_request(target, container, name, init) {
    ContainerTerminalRequest::Exec(request) => {
      periphery.request(request).await.context(
        "Failed to create Container Exec Terminal on Periphery",
      )
    }
    ContainerTerminalRequest::Attach(request) => {
      periphery.request(request).await.context(
        "Failed to create Container Attach Terminal on Periphery",
      )
    }
  }
}

/// The Periphery request creating a container terminal, by the
/// terminal mode ([create_container_terminal_inner]).
#[derive(Debug)]
enum ContainerTerminalRequest {
  Exec(api::terminal::CreateContainerExecTerminal),
  Attach(api::terminal::CreateContainerAttachTerminal),
}

fn container_terminal_request(
  target: TerminalTarget,
  container: String,
  name: Option<String>,
  InitTerminal {
    command,
    recreate,
    mode,
  }: InitTerminal,
) -> ContainerTerminalRequest {
  match mode.unwrap_or_default() {
    ContainerTerminalMode::Exec => ContainerTerminalRequest::Exec(
      api::terminal::CreateContainerExecTerminal {
        name,
        target,
        container,
        command,
        recreate,
      },
    ),
    ContainerTerminalMode::Attach => {
      ContainerTerminalRequest::Attach(
        api::terminal::CreateContainerAttachTerminal {
          name,
          target,
          container,
          recreate,
        },
      )
    }
  }
}

/// `target` with the Server it names replaced by `id`, the id the name
/// resolved to: Periphery keys terminals by the ids. The container
/// stays.
pub fn target_by_id(
  target: TerminalTarget,
  id: String,
) -> TerminalTarget {
  match target {
    TerminalTarget::Server { .. } => {
      TerminalTarget::Server { server: Some(id) }
    }
    TerminalTarget::Container { container, .. } => {
      TerminalTarget::Container {
        server: id,
        container,
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::terminal::TerminalRecreateMode;

  use super::*;

  /// `target_by_id` replaces what the target names with the id it
  /// resolved to and keeps the container.
  #[test]
  fn targets_by_id_keep_the_container() {
    let id = || String::from("6750a1b2c3d4e5f6a7b8c9d0");
    assert_eq!(
      target_by_id(TerminalTarget::Server { server: None }, id()),
      TerminalTarget::Server { server: Some(id()) }
    );
    assert_eq!(
      target_by_id(
        TerminalTarget::Container {
          server: String::from("host"),
          container: String::from("web-1"),
        },
        id()
      ),
      TerminalTarget::Container {
        server: id(),
        container: String::from("web-1"),
      }
    );
  }

  /// K2-9: a container terminal is created on Periphery under the
  /// resolved target (by the ids), whatever the request named, so the
  /// connect / list / delete paths, which address it by the ids, find
  /// it again.
  #[test]
  fn container_terminals_are_created_under_the_resolved_target() {
    let named = TerminalTarget::Container {
      server: String::from("host"),
      container: String::from("web-1"),
    };
    let resolved = target_by_id(named, String::from("server-id"));
    for mode in
      [ContainerTerminalMode::Exec, ContainerTerminalMode::Attach]
    {
      let request = container_terminal_request(
        resolved.clone(),
        String::from("web-1"),
        Some(String::from("debug")),
        InitTerminal {
          command: Some(String::from("bash")),
          recreate: TerminalRecreateMode::Always,
          mode: Some(mode),
        },
      );
      let created = match request {
        ContainerTerminalRequest::Exec(request) => {
          assert!(matches!(mode, ContainerTerminalMode::Exec));
          assert_eq!(request.container, "web-1");
          assert_eq!(request.name.as_deref(), Some("debug"));
          assert_eq!(request.command.as_deref(), Some("bash"));
          request.target
        }
        ContainerTerminalRequest::Attach(request) => {
          assert!(matches!(mode, ContainerTerminalMode::Attach));
          assert_eq!(request.container, "web-1");
          request.target
        }
      };
      assert_eq!(created, resolved);
      // DeleteTerminal / ListTerminals / connect address it by the
      // id target.
      assert!(created.matches_on_server(&resolved));
    }
  }
}
