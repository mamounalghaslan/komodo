//! The alert for a daily job which failed.

use anyhow::Context as _;
use database::{
  bson::{doc, oid::ObjectId, to_bson},
  mungos::find::find_collect,
};
use komodo_client::entities::{
  ResourceTarget,
  alert::{Alert, AlertData, SeverityLevel},
  komodo_timestamp,
  monitor_settings::JobKind,
  update::{Log, Update},
};
use tokio::sync::Mutex;

use crate::{
  alert::send_alerts,
  helpers::query::{get_monitor_settings, last_monitor_settings},
  state::db_client,
};

use super::{reason::short_reason, resolve_alerts, update_alerts};

/// How many failed steps of a run its alert names, eg. the Servers
/// whose key wasn't rotated.
const MAX_STEPS: usize = 3;

/// To be called after every run of a job, however it was started: a
/// failed one opens the alert of the job, or updates the open one, and
/// a successful one closes it. `run` is the finished Update, or why
/// there is none.
pub async fn job_finished(job: JobKind, run: anyhow::Result<Update>) {
  // Two runs which finish together don't both open an alert.
  static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());
  let _guard = ONE_AT_A_TIME.lock().await;

  let enabled = match get_monitor_settings().await {
    Ok(settings) => settings.alert_job_failed,
    Err(_) => {
      last_monitor_settings().lock().unwrap().alert_job_failed
    }
  };
  let open = open_alerts(job).await;

  let (update_id, reason) = match run {
    Ok(update) if update.success => {
      let open = open
        .inspect_err(|e| error!("{e:#}"))
        .unwrap_or_default()
        .into_iter()
        .map(|mut alert| {
          // Only for the message: stored, it keeps the failed run.
          alert.data = AlertData::JobFailed {
            job,
            update_id: Some(update.id.clone()),
            reason: String::new(),
          };
          (alert, enabled)
        })
        .collect::<Vec<_>>();
      return resolve_alerts(&open).await;
    }
    Ok(update) => (Some(update.id.clone()), failure_reason(&update)),
    Err(e) => (None, short_reason(&e.to_string())),
  };
  if !enabled {
    return;
  }

  let data = AlertData::JobFailed {
    job,
    update_id,
    reason,
  };
  let new = Alert {
    id: ObjectId::new().to_hex(),
    ts: komodo_timestamp(),
    level: SeverityLevel::Critical,
    target: ResourceTarget::system(),
    data: data.clone(),
    ..Default::default()
  };
  // Sent in any case. The database being away may be why the job
  // failed.
  match open.map(|open| open.into_iter().next()) {
    Ok(Some(open)) => {
      let alert = Alert { data, ..open };
      return update_alerts(&[(alert, true)]).await;
    }
    Ok(None) => {
      if let Err(e) = db_client().alerts.insert_one(&new).await {
        error!("Failed to store the alert of a failed job | {e:#}");
      }
    }
    Err(e) => error!("{e:#}"),
  }
  send_alerts(&[new]).await;
}

async fn open_alerts(job: JobKind) -> anyhow::Result<Vec<Alert>> {
  let job = to_bson(&job).context("Failed to serialize the job")?;
  find_collect(
    &db_client().alerts,
    doc! {
      "resolved": false,
      "data.type": "JobFailed",
      "data.data.job": job,
    },
    None,
  )
  .await
  .context("Failed to get the open alert of a job from db")
}

/// Why the run failed: what its failed steps say, without the errors
/// behind them, which can quote what is stored encrypted.
fn failure_reason(update: &Update) -> String {
  let failed = update
    .logs
    .iter()
    .filter(|log| !log.success)
    .collect::<Vec<_>>();
  let mut reasons = failed
    .iter()
    .take(MAX_STEPS)
    .map(|log| step_reason(log))
    .collect::<Vec<_>>();
  if failed.len() > MAX_STEPS {
    reasons.push(format!(
      "And {} more, see Updates",
      failed.len() - MAX_STEPS
    ));
  }
  reasons.join(". ")
}

fn step_reason(log: &Log) -> String {
  // An error of Komodo's own, as `format_serror` writes it: what it was
  // doing, then the errors behind it on lines of their own.
  match without_markup(&log.stderr).strip_prefix("ERROR: ") {
    Some(error) => short_reason(error),
    None => format!("The step \"{}\" failed, see Updates", log.stage),
  }
}

/// The text of a log without the tags for its colors.
fn without_markup(log: &str) -> String {
  let mut text = String::with_capacity(log.len());
  let mut rest = log;
  while let Some(start) = rest.find("<span ") {
    text.push_str(&rest[..start]);
    rest = match rest[start..].find('>') {
      Some(end) => &rest[start + end + 1..],
      None => "",
    };
  }
  text.push_str(rest);
  text.replace("</span>", "")
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use anyhow::anyhow;
  use database::mungos::mongodb::bson::doc;
  use komodo_client::entities::{
    ResourceTarget,
    alert::{Alert, AlertData, AlertDataVariant, SeverityLevel},
  };

  use crate::{
    alert::tests::{insert_alerter, test_endpoint},
    state::db_client,
  };

  use super::*;

  fn update(id: &str, errors: &[(&str, String)]) -> Update {
    let mut update = Update {
      id: id.to_string(),
      success: true,
      ..Default::default()
    };
    update.push_simple_log("Fine", String::from("with a p4ssword"));
    for (stage, error) in errors {
      update.push_error_log(stage, error.clone());
    }
    update.finalize();
    update
  }

  fn formatted(error: anyhow::Error) -> String {
    formatting::format_serror(&error.into())
  }

  #[test]
  fn the_reason_is_what_the_failed_steps_say() {
    let failed =
      |errors: &[(&str, String)]| failure_reason(&update("", errors));
    let denied = || {
      formatted(
        anyhow!("p4ssword of the database")
          .context("Failed to create backup folder"),
      )
    };
    assert_eq!(
      failed(&[("Backup Core Database", denied())]),
      "Failed to create backup folder"
    );
    // Not formatted as an error of Komodo's own.
    assert_eq!(
      failed(&[("Spawn Error", String::from("Panic(p4ssword)"))]),
      "The step \"Spawn Error\" failed, see Updates"
    );
    let rotation = |name: &str| {
      let error = anyhow!("no answer").context(format!(
        "Failed to rotate {} keys",
        formatting::bold(name)
      ));
      ("Key Rotation Failure", formatted(error))
    };
    assert_eq!(
      failed(&[rotation("web-1"), rotation("web-2")]),
      "Failed to rotate web-1 keys. Failed to rotate web-2 keys"
    );
    let many = ["a", "b", "c", "d", "e"].map(rotation);
    assert_eq!(
      failed(&many),
      "Failed to rotate a keys. Failed to rotate b keys. Failed to rotate c keys. And 2 more, see Updates"
    );
  }

  async fn stored() -> Vec<Alert> {
    let filter = doc! { "data.type": "JobFailed" };
    database::mungos::find::find_collect(
      &db_client().alerts,
      filter,
      None,
    )
    .await
    .unwrap()
  }

  /// What an alert says of the run.
  fn run_of(alert: &Alert) -> (JobKind, Option<&str>, &str) {
    let AlertData::JobFailed {
      job,
      update_id,
      reason,
    } = &alert.data
    else {
      panic!("expected JobFailed, got {:?}", alert.data);
    };
    (*job, update_id.as_deref(), reason)
  }

  async fn switch(enabled: bool) {
    use komodo_client::{
      api::write::UpdateAlertSwitch,
      entities::{monitor_settings::AlertSwitch, user::system_user},
    };
    use mogh_resolver::Resolve as _;
    let settings = UpdateAlertSwitch {
      alert: AlertSwitch::JobFailed,
      enabled,
    }
    .resolve(&crate::api::write::WriteArgs {
      user: system_user().to_owned(),
    })
    .await
    .unwrap();
    assert_eq!(settings.alert_job_failed, enabled);
    assert!(settings.alert_server_offline);
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn a_failed_job_has_one_alert_until_it_succeeds() {
    use JobKind::{BackupDatabase, RotateServerKeys};

    crate::encryption::init_test_keys();
    let db = crate::state::init_test_db_client("job_alerts").await;
    let server = ResourceTarget::Server(String::from("server-1"));
    let [all, all_but, only, disks] =
      [(); 4].map(|_| test_endpoint(vec![], Duration::ZERO));
    let (all, all_but, only, disks) =
      tokio::join!(all, all_but, only, disks);
    insert_alerter(&all.url, |_| {}).await;
    insert_alerter(&all_but.url, |config| {
      config.except_resources = vec![server.clone()];
    })
    .await;
    insert_alerter(&only.url, |config| {
      config.resources = vec![server.clone()];
    })
    .await;
    insert_alerter(&disks.url, |config| {
      config.alert_types = vec![AlertDataVariant::ServerDisk.into()];
    })
    .await;

    let failed = |id: &str, error: &str| {
      let error =
        formatted(anyhow!("behind").context(error.to_string()));
      Ok(update(id, &[("Step", error)]))
    };
    let succeeded = |id: &str| Ok(update(id, &[]));

    // Nothing to close.
    job_finished(BackupDatabase, succeeded("0")).await;
    assert!(stored().await.is_empty());

    job_finished(BackupDatabase, failed("1", "Disk full")).await;
    job_finished(RotateServerKeys, failed("2", "No answer")).await;
    job_finished(BackupDatabase, failed("3", "Still full")).await;
    let sent = all.sent(3).await;
    assert_eq!(
      sent.iter().map(run_of).collect::<Vec<_>>(),
      [
        (BackupDatabase, Some("1"), "Disk full"),
        (RotateServerKeys, Some("2"), "No answer"),
        (BackupDatabase, Some("3"), "Still full"),
      ]
    );
    for alert in &sent {
      assert_eq!(alert.level, SeverityLevel::Critical);
      assert_eq!(alert.target, ResourceTarget::system());
    }
    // One per job, updated.
    assert_eq!(sent[0].id, sent[2].id);
    let alerts = stored().await;
    assert_eq!(
      alerts.iter().map(run_of).collect::<Vec<_>>(),
      [
        (BackupDatabase, Some("3"), "Still full"),
        (RotateServerKeys, Some("2"), "No answer"),
      ]
    );
    assert_eq!(alerts[0].id, sent[0].id);
    assert_eq!(alerts[0].ts, sent[0].ts);

    job_finished(BackupDatabase, succeeded("4")).await;
    let sent = all.sent(4).await;
    assert!(sent[3].resolved);
    assert_eq!(sent[3].level, SeverityLevel::Ok);
    assert_eq!(run_of(&sent[3]), (BackupDatabase, Some("4"), ""));
    let alerts = stored().await;
    assert_eq!(
      (alerts[0].resolved, alerts[1].resolved),
      (true, false)
    );
    // It keeps the run which failed.
    assert_eq!(run_of(&alerts[0]).1, Some("3"));

    // Without an Update.
    let no_update = Err(anyhow!("Server selection timeout"))
      .context("Failed to query to db");
    job_finished(BackupDatabase, no_update).await;
    let sent = all.sent(5).await;
    assert_eq!(
      run_of(&sent[4]),
      (BackupDatabase, None, "Failed to query to db")
    );
    assert_ne!(sent[4].id, sent[0].id);

    // The filters of the destinations.
    assert_eq!(all_but.sent(5).await.len(), 5);
    only.sent(0).await;
    disks.sent(0).await;

    // Off: the next poll closes the open ones, and none opens.
    switch(false).await;
    crate::monitor::alert::check_alerts(1).await;
    assert!(stored().await.iter().all(|alert| alert.resolved));
    job_finished(BackupDatabase, failed("5", "Disk full")).await;
    assert_eq!(stored().await.len(), 3);
    all.sent(5).await;
    // On: the open alert stays through a poll.
    switch(true).await;
    job_finished(BackupDatabase, failed("6", "Disk full")).await;
    crate::monitor::alert::check_alerts(1).await;
    let open = stored().await;
    assert_eq!(open.iter().filter(|a| !a.resolved).count(), 1);
    all.sent(6).await;
    db.db.drop().await.unwrap();
  }
}
