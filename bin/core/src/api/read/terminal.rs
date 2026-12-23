use std::cmp::Ordering;

use anyhow::Context as _;
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use komodo_client::{
  api::read::{ListTerminals, ListTerminalsResponse},
  entities::{
    permission::PermissionLevel,
    server::Server,
    terminal::{Terminal, TerminalSortBy, TerminalTarget},
    user::User,
  },
};
use mogh_resolver::Resolve;

use crate::{
  helpers::{reachable_periphery_client, terminal::terminal_host},
  permission::cached_resources_for_user,
  state::all_resources_cache,
};

use super::{ReadArgs, list_limit};

//

impl Resolve<ReadArgs> for ListTerminals {
  async fn resolve(
    self,
    ReadArgs { user }: &ReadArgs,
  ) -> mogh_error::Result<ListTerminalsResponse> {
    let mut terminals = match self.target {
      None => {
        list_all_terminals_for_user(user, self.use_names).await?
      }
      Some(target) => {
        // The target by the ids, as Periphery keys the terminals,
        // whatever the request named.
        let (target, server) = terminal_host(target, user).await?;
        list_terminals_on_server(&server, Some(target)).await?
      }
    };

    // The terminals come from Periphery agents rather than the db,
    // so the terms filter / sort / pagination are applied in memory.
    if !self.terms.is_empty() {
      let terms = self
        .terms
        .iter()
        .map(|term| term.to_lowercase())
        .collect::<Vec<_>>();
      terminals.retain(|terminal| {
        let name = terminal.name.to_lowercase();
        terms.iter().all(|term| name.contains(term))
      });
    }

    // All comparators fall back to name based sorting for equal
    // sort keys, inside `compare`, so descending sorts are fully
    // descending, matching the List<Resource> apis.
    let compare: fn(&Terminal, &Terminal) -> Ordering =
      match self.sort_by {
        TerminalSortBy::Name => |a, b| a.name.cmp(&b.name),
        TerminalSortBy::Target => |a, b| {
          a.target.cmp(&b.target).then_with(|| a.name.cmp(&b.name))
        },
        TerminalSortBy::Command => |a, b| {
          a.command.cmp(&b.command).then_with(|| a.name.cmp(&b.name))
        },
        TerminalSortBy::Size => |a, b| {
          a.stored_size_kb
            .total_cmp(&b.stored_size_kb)
            .then_with(|| a.name.cmp(&b.name))
        },
        TerminalSortBy::Created => |a, b| {
          a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.name.cmp(&b.name))
        },
      };
    if self.sort_desc {
      terminals.sort_by(|a, b| compare(b, a));
    } else {
      terminals.sort_by(compare);
    }

    let limit = list_limit(self.limit);
    let skip = limit.saturating_mul(self.page) as usize;
    let take = if limit == 0 {
      usize::MAX
    } else {
      limit as usize
    };
    Ok(terminals.into_iter().skip(skip).take(take).collect())
  }
}

/// The terminals of every Server the user can use the terminals of.
/// Polled (eg. every 15 s while the omni search is open), so the
/// Servers come from the all resources cache, not their collection:
/// only their names, hosts and permissions are needed, which every
/// resource write reloads.
async fn list_all_terminals_for_user(
  user: &User,
  use_names: bool,
) -> mogh_error::Result<Vec<Terminal>> {
  let all = all_resources_cache().load_full();
  let servers = cached_resources_for_user::<Server>(
    &all,
    user,
    PermissionLevel::Read.terminal(),
  )
  .await?;

  let terminals = servers
    .into_iter()
    .map(|server| async move {
      (list_terminals_on_server(server, None).await, server)
    })
    .collect::<FuturesUnordered<_>>()
    .collect::<Vec<_>>()
    .await
    .into_iter()
    // The other Servers' terminals are listed without one which
    // can't be reached.
    .filter_map(|(terminals, server)| Some((terminals.ok()?, server)))
    .flat_map(|(terminals, server)| {
      let listed = if use_names { &server.name } else { &server.id };
      terminals.into_iter().map(move |mut terminal| {
        match &mut terminal.target {
          TerminalTarget::Server { server } => {
            *server = Some(listed.clone())
          }
          TerminalTarget::Container { server, .. } => {
            *server = listed.clone()
          }
        }
        terminal.target_name = Some(server.name.clone());
        terminal
      })
    })
    .collect();

  Ok(terminals)
}

async fn list_terminals_on_server(
  server: &Server,
  target: Option<TerminalTarget>,
) -> mogh_error::Result<Vec<Terminal>> {
  reachable_periphery_client(server, "list terminals")
    .await?
    .request(periphery_client::api::terminal::ListTerminals {
      target,
    })
    .await
    .with_context(|| {
      format!(
        "Failed to get Terminal list from Server {} ({})",
        server.name, server.id
      )
    })
    .map_err(Into::into)
}
