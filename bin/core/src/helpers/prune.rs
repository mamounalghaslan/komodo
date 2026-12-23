use anyhow::Context;
use async_timing_util::{
  ONE_DAY_MS, Timelength, unix_timestamp_ms, wait_until_timelength,
};
use database::mungos::mongodb::{Collection, bson::doc};
use komodo_client::entities::alert::Alert;

use crate::{config::core_config, state::db_client};

pub fn spawn_prune_loop() {
  tokio::spawn(async move {
    loop {
      wait_until_timelength(Timelength::OneDay, 5000).await;
      let (stats_res, alerts_res, logins_res, updates_res) = tokio::join!(
        prune_stats(),
        prune_alerts(),
        prune_login_records(),
        prune_updates()
      );
      if let Err(e) = stats_res {
        error!("error in pruning stats | {e:#}");
      }
      if let Err(e) = alerts_res {
        error!("error in pruning alerts | {e:#}");
      }
      if let Err(e) = logins_res {
        error!("error in pruning login records | {e:#}");
      }
      if let Err(e) = updates_res {
        error!("error in pruning updates | {e:#}");
      }
    }
  });
}

async fn prune_stats() -> anyhow::Result<()> {
  if core_config().keep_stats_for_days == 0 {
    return Ok(());
  }
  let delete_before_ts = (unix_timestamp_ms()
    - core_config().keep_stats_for_days as u128 * ONE_DAY_MS)
    as i64;
  let res = db_client()
    .stats
    .delete_many(doc! {
      "ts": { "$lt": delete_before_ts }
    })
    .await?;
  if res.deleted_count > 0 {
    info!("deleted {} stats from db", res.deleted_count);
  }
  Ok(())
}

async fn prune_alerts() -> anyhow::Result<()> {
  if core_config().keep_alerts_for_days == 0 {
    return Ok(());
  }
  let delete_before_ts = (unix_timestamp_ms()
    - core_config().keep_alerts_for_days as u128 * ONE_DAY_MS)
    as i64;
  let deleted =
    delete_old_alerts(&db_client().alerts, delete_before_ts).await?;
  if deleted > 0 {
    info!("deleted {deleted} alerts from db");
  }
  Ok(())
}

/// Deletes the alerts resolved before `delete_before_ts`, however
/// long ago they opened. Never the ones still open.
async fn delete_old_alerts(
  alerts: &Collection<Alert>,
  delete_before_ts: i64,
) -> anyhow::Result<u64> {
  let old = || doc! { "$lt": delete_before_ts };
  let res = alerts
    .delete_many(doc! {
      "resolved": true,
      "$or": [
        { "resolved_ts": old() },
        // Resolved without a time: all there is to go by.
        { "resolved_ts": null, "ts": old() },
      ],
    })
    .await
    .context("failed to delete old alerts from db")?;
  Ok(res.deleted_count)
}

async fn prune_login_records() -> anyhow::Result<()> {
  let days = core_config().keep_login_records_for_days;
  if days == 0 {
    return Ok(());
  }
  let delete_before_ts =
    (unix_timestamp_ms() - days as u128 * ONE_DAY_MS) as i64;
  let res = db_client()
    .login_records
    .delete_many(doc! { "ts": { "$lt": delete_before_ts } })
    .await
    .context("failed to delete old login records from db")?;
  if res.deleted_count > 0 {
    info!("deleted {} login records from db", res.deleted_count);
  }
  Ok(())
}

/// On startup, before the pass which encrypts the stored Updates
/// ([crate::encryption::spawn_update_pass]): the Updates which
/// `keep_updates_for_days` prunes are deleted now rather than at the
/// next daily cycle. So the history of an install upgraded from
/// before 2.4 is not encrypted only to be deleted.
pub async fn prune_updates_on_startup() {
  if let Err(e) = prune_updates().await {
    error!("error in pruning updates | {e:#}");
  }
}

async fn prune_updates() -> anyhow::Result<()> {
  let days = core_config().keep_updates_for_days;
  if days == 0 {
    return Ok(());
  }
  let delete_before_ts =
    (unix_timestamp_ms() - days as u128 * ONE_DAY_MS) as i64;
  let res = db_client()
    .updates
    .delete_many(doc! {
      "start_ts": { "$lt": delete_before_ts },
      // Never prune updates which are still running.
      "status": "Complete",
    })
    .await
    .context("failed to delete old updates from db")?;
  if res.deleted_count > 0 {
    info!("deleted {} updates from db", res.deleted_count);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::alert::AlertData;

  use super::*;

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn retention_counts_from_resolution() {
    let db =
      crate::helpers::index_use::live_database("alert_retention")
        .await;
    let alerts = database::Client::from_database(db.clone())
      .await
      .unwrap()
      .alerts;
    let now = unix_timestamp_ms() as i64;
    let days_ago = |days: i64| now - days * ONE_DAY_MS as i64;
    let alert = |opened, resolved: Option<i64>| Alert {
      ts: days_ago(opened),
      resolved: resolved.is_some(),
      resolved_ts: resolved.map(days_ago),
      data: AlertData::None {},
      ..Default::default()
    };
    let without_a_time = |opened| Alert {
      resolved: true,
      ..alert(opened, None)
    };
    alerts
      .insert_many([
        alert(30, Some(1)),
        alert(40, Some(15)),
        alert(50, None),
        without_a_time(13),
        without_a_time(20),
      ])
      .await
      .unwrap();

    let deleted =
      delete_old_alerts(&alerts, days_ago(14)).await.unwrap();
    assert_eq!(deleted, 2);
    let mut kept =
      database::mungos::find::find_collect(&alerts, None, None)
        .await
        .unwrap()
        .into_iter()
        .map(|alert| (now - alert.ts) / ONE_DAY_MS as i64)
        .collect::<Vec<_>>();
    kept.sort();
    assert_eq!(kept, [13, 30, 50]);
    db.drop().await.unwrap();
  }
}
