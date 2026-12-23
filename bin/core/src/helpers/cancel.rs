//! Refusing a cancel which has nothing to cancel
//! ([validate_cancel_run]). What takes a cancel is in
//! [BuilderRun](super::builder::BuilderRun).

use anyhow::Context;
use database::mungos::mongodb::bson::{Document, doc};
use komodo_client::entities::{
  Operation, ResourceTarget, update::UpdateStatus,
};

use crate::helpers::{
  query::{latest_run, latest_runs},
  update::UpdateRun,
};

/// Refuses a cancel (CancelBuild, CancelRepoBuild) before its Update
/// is stored, when there is nothing to cancel: the `target` isn't
/// `running` (the flag of its action state the cancel's resolver
/// checks too, eg. a Build's `building`), none
/// of its `runs` is in progress, or a newer `cancel` of it which
/// didn't fail exists already. A failed cancel (eg. one sent while
/// nothing was building) cancelled nothing, so it doesn't count.
/// `noun` names the run in the messages ("Build", "Repo build").
///
/// The run in progress isn't always the latest run: one started
/// while it runs is refused as busy, and leaves a failed Update
/// after it. It is looked up by its `status`, which no index of the
/// Updates holds: with none in progress, the lookup reads every run
/// of the target. So the flag is checked first, without the
/// database.
pub async fn validate_cancel_run(
  target: &ResourceTarget,
  running: bool,
  runs: &[Operation],
  cancel: Operation,
  noun: &'static str,
) -> anyhow::Result<()> {
  let (variant, id) = target.extract_variant_id();
  refuse_cancel(noun, running, || async {
    let (runs, cancel) = tokio::try_join!(
      latest_runs(variant, id, runs, in_progress(), 1),
      latest_run(variant, id, cancel, doc! { "success": true }),
    )
    .context(
      "Failed to query the run in progress and the latest cancel",
    )?;
    anyhow::Ok((runs.into_iter().next(), cancel))
  })
  .await
}

/// [validate_cancel_run], with `lookup` reading the run in progress
/// and the latest cancel which didn't fail. It runs only while the
/// target is `running`.
async fn refuse_cancel<F>(
  noun: &'static str,
  running: bool,
  lookup: impl FnOnce() -> F,
) -> anyhow::Result<()>
where
  F: Future<
    Output = anyhow::Result<(Option<UpdateRun>, Option<UpdateRun>)>,
  >,
{
  if !running {
    return Err(CancelRefusal::NothingInProgress(noun).into());
  }
  let (run, cancel) = lookup().await?;
  match cancel_refusal(noun, run.as_ref(), cancel.as_ref()) {
    None => Ok(()),
    Some(refusal) => Err(refusal.into()),
  }
}

/// Why a cancel has nothing to do. The request conflicts with the
/// state of the run: the execute API answers it with `409`.
#[derive(Debug, PartialEq)]
pub enum CancelRefusal {
  NothingInProgress(&'static str),
  AlreadyCancelled(&'static str),
}

impl std::fmt::Display for CancelRefusal {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      CancelRefusal::NothingInProgress(noun) => {
        write!(f, "No {} in progress", noun.to_lowercase())
      }
      CancelRefusal::AlreadyCancelled(noun) => {
        write!(f, "{noun} has already been cancelled")
      }
    }
  }
}

impl std::error::Error for CancelRefusal {}

/// What [validate_cancel_run] matches the run to cancel by.
fn in_progress() -> Document {
  doc! { "status": UpdateStatus::InProgress.as_ref() }
}

/// Why a cancel has nothing to do, from the latest run in progress
/// and the latest cancel which didn't fail.
fn cancel_refusal(
  noun: &'static str,
  latest_run: Option<&UpdateRun>,
  latest_cancel: Option<&UpdateRun>,
) -> Option<CancelRefusal> {
  let Some(run) =
    latest_run.filter(|run| run.status == UpdateStatus::InProgress)
  else {
    return Some(CancelRefusal::NothingInProgress(noun));
  };
  match latest_cancel {
    Some(cancel) if cancel.start_ts > run.start_ts => {
      Some(CancelRefusal::AlreadyCancelled(noun))
    }
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use std::sync::atomic::{AtomicUsize, Ordering};

  use super::*;

  fn update(start_ts: i64, status: UpdateStatus) -> UpdateRun {
    UpdateRun {
      start_ts,
      status,
      success: true,
      ..Default::default()
    }
  }

  #[test]
  fn only_a_newer_cancel_of_a_running_build_refuses() {
    let running = update(2, UpdateStatus::InProgress);
    let finished = update(2, UpdateStatus::Complete);
    let older_cancel = update(1, UpdateStatus::Complete);
    let newer_cancel = update(3, UpdateStatus::Complete);
    let refusal = |run, cancel| cancel_refusal("Build", run, cancel);
    let nothing = Some(CancelRefusal::NothingInProgress("Build"));
    assert_eq!(refusal(None, None), nothing);
    assert_eq!(refusal(Some(&finished), None), nothing);
    assert_eq!(refusal(Some(&running), None), None);
    assert_eq!(refusal(Some(&running), Some(&older_cancel)), None);
    assert_eq!(
      refusal(Some(&running), Some(&newer_cancel)),
      Some(CancelRefusal::AlreadyCancelled("Build"))
    );
    // A finished build is not cancellable, cancelled or not.
    assert_eq!(
      refusal(Some(&finished), Some(&newer_cancel)),
      nothing
    );
    assert_eq!(
      CancelRefusal::NothingInProgress("Repo build").to_string(),
      "No repo build in progress"
    );
    assert_eq!(
      CancelRefusal::AlreadyCancelled("Build").to_string(),
      "Build has already been cancelled"
    );
    // The run is looked up among the ones in progress: a later run
    // refused as busy (complete, failed) doesn't hide it.
    assert_eq!(in_progress(), doc! { "status": "InProgress" });
  }

  /// A cancel while nothing runs (its action state's flag isn't set)
  /// is refused without the database: the lookup of the run in
  /// progress would read every run of the target to find none. While
  /// it runs, the lookup decides.
  #[tokio::test]
  async fn a_cancel_of_nothing_running_is_refused_without_a_query() {
    let lookups = AtomicUsize::new(0);
    let refused = refuse_cancel("Build", false, || async {
      lookups.fetch_add(1, Ordering::SeqCst);
      anyhow::Ok((Some(update(2, UpdateStatus::InProgress)), None))
    })
    .await
    .unwrap_err();
    assert_eq!(
      refused.downcast_ref::<CancelRefusal>(),
      Some(&CancelRefusal::NothingInProgress("Build"))
    );
    assert_eq!(lookups.load(Ordering::SeqCst), 0);

    refuse_cancel("Build", true, || async {
      lookups.fetch_add(1, Ordering::SeqCst);
      anyhow::Ok((Some(update(2, UpdateStatus::InProgress)), None))
    })
    .await
    .unwrap();
    let refused = refuse_cancel("Build", true, || async {
      lookups.fetch_add(1, Ordering::SeqCst);
      anyhow::Ok((
        Some(update(2, UpdateStatus::InProgress)),
        Some(update(3, UpdateStatus::InProgress)),
      ))
    })
    .await
    .unwrap_err();
    assert_eq!(
      refused.downcast_ref::<CancelRefusal>(),
      Some(&CancelRefusal::AlreadyCancelled("Build"))
    );
    assert_eq!(lookups.load(Ordering::SeqCst), 2);
  }
}
