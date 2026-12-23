use std::{sync::OnceLock, time::Duration};

use anyhow::{Context, anyhow};
use database::encryption::FieldId;
use komodo_client::{
  api::execute::*,
  entities::{
    build::Build, repo::Repo, update::Update, user::git_webhook_user,
  },
};
use mogh_resolver::Resolve;
use serde::Deserialize;

use crate::{
  api::execute::{ExecuteArgs, ExecuteRequest, run_inline},
  encryption::{BUILD_WEBHOOK_SECRET, REPO_WEBHOOK_SECRET},
  resource,
  state::action_states,
};

use super::ListenerLockCache;

// =======
//  BUILD
// =======

impl super::CustomSecret for Build {
  const WEBHOOK_SECRET: FieldId = BUILD_WEBHOOK_SECRET;
  fn stored_custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

pub async fn handle_build_webhook<B: super::ExtractBranch>(
  build: Build,
  body: String,
) -> anyhow::Result<()> {
  if !build.config.webhook_enabled {
    return Ok(());
  }

  let branch =
    webhook_branch(&build.config.linked_repo, build.config.branch)
      .await?;

  if !B::branch_matches(&body, &branch)? {
    return Ok(());
  }

  // Cancel if currently building
  if action_states()
    .build
    .get(&build.id)
    .await
    .and_then(|states| {
      states.get().ok().map(|states| states.building)
    })
    .unwrap_or_default()
  {
    // A failed cancel doesn't stop the new build,
    // the poll below gives up if the old one keeps running.
    let _ = run_as_webhook(
      CancelBuild {
        build: build.id.clone(),
      },
      ExecuteRequest::CancelBuild,
    )
    .await;

    poll_build_until_cancelled(&build.id).await?;
  }

  run_as_webhook(
    RunBuild { build: build.id },
    ExecuteRequest::RunBuild,
  )
  .await
}

/// Runs a webhook triggered execution as the git webhook user (see
/// [run_inline]), to completion, so the resource's listener lock
/// queues the next webhook. A failed execution is an error for the
/// webhook log, pointing at its Update.
async fn run_as_webhook<R>(
  request: R,
  wrap: fn(R) -> ExecuteRequest,
) -> anyhow::Result<()>
where
  R: Resolve<ExecuteArgs, Response = Update, Error = mogh_error::Error>
    + Clone,
{
  let update = run_inline(request, wrap, git_webhook_user()).await?;
  if update.success {
    Ok(())
  } else {
    Err(anyhow!("Execution failed, see Update {}", update.id))
  }
}

/// The branch a push must be to: the linked Repo's when the resource
/// links one (its own branch is unused then), else its own.
async fn webhook_branch(
  linked_repo: &str,
  branch: String,
) -> anyhow::Result<String> {
  if linked_repo.is_empty() {
    return Ok(branch);
  }
  let repo = resource::get::<Repo>(linked_repo)
    .await
    .context("Failed to find 'linked_repo'")?;
  Ok(repo.config.branch)
}

async fn poll_build_until_cancelled(
  build_id: &String,
) -> anyhow::Result<()> {
  let action_states = action_states();
  // Poll to ensure cancelled
  for _ in 0..10 {
    if !action_states
      .build
      .get(build_id)
      .await
      .and_then(|states| {
        states.get().ok().map(|states| states.building)
      })
      .unwrap_or_default()
    {
      return Ok(());
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
  }
  Err(anyhow!("Build still running after cancel"))
}

// ======
//  REPO
// ======

impl super::CustomSecret for Repo {
  const WEBHOOK_SECRET: FieldId = REPO_WEBHOOK_SECRET;
  fn stored_custom_secret(resource: &Self) -> &str {
    &resource.config.webhook_secret
  }
}

fn repo_locks() -> &'static ListenerLockCache {
  static REPO_LOCKS: OnceLock<ListenerLockCache> = OnceLock::new();
  REPO_LOCKS.get_or_init(Default::default)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoWebhookOption {
  Clone,
  Pull,
  Build,
}

pub async fn handle_repo_webhook<B: super::ExtractBranch>(
  option: RepoWebhookOption,
  repo: Repo,
  body: String,
) -> anyhow::Result<()> {
  if !repo.config.webhook_enabled {
    return Ok(());
  }

  // Acquire and hold lock to make a task queue for
  // subsequent listener calls on same resource.
  // It would fail if we let it go through from action state busy.
  let lock = repo_locks().get_or_insert_default(&repo.id).await;
  let _lock = lock.lock().await;

  if !B::branch_matches(&body, &repo.config.branch)? {
    return Ok(());
  }

  let repo = repo.id;
  match option {
    RepoWebhookOption::Clone => {
      run_as_webhook(CloneRepo { repo }, ExecuteRequest::CloneRepo)
        .await
    }
    RepoWebhookOption::Pull => {
      run_as_webhook(PullRepo { repo }, ExecuteRequest::PullRepo)
        .await
    }
    RepoWebhookOption::Build => {
      run_as_webhook(BuildRepo { repo }, ExecuteRequest::BuildRepo)
        .await
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Without a linked Repo, the resource's own branch is the one
  /// a push must be to (no lookup).
  #[tokio::test]
  async fn own_branch_without_a_linked_repo() {
    let branch =
      webhook_branch("", String::from("release")).await.unwrap();
    assert_eq!(branch, "release");
  }
}
