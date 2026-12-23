use formatting::format_serror;
use komodo_client::{
  api::execute::TestAlerter,
  entities::{
    alert::{Alert, AlertData, SeverityLevel},
    alerter::Alerter,
    komodo_timestamp,
    permission::PermissionLevel,
  },
};
use mogh_resolver::Resolve;

use crate::{
  alert::{AlertSendResult, send_alert_to_alerter},
  helpers::update::update_update,
  permission::get_check_permissions,
};

use super::ExecuteArgs;

impl Resolve<ExecuteArgs> for TestAlerter {
  #[instrument(
    "TestAlerter",
    skip_all,
    fields(
      task_id = task_id.to_string(),
      operator = user.id,
      update_id = update.id,
      alerter = self.alerter,
    )
  )]
  async fn resolve(
    self,
    ExecuteArgs {
      user,
      update,
      task_id,
    }: &ExecuteArgs,
  ) -> Result<Self::Response, Self::Error> {
    let alerter = get_check_permissions::<Alerter>(
      &self.alerter,
      user,
      PermissionLevel::Execute.into(),
    )
    .await?;

    let mut update = update.clone();

    let ts = komodo_timestamp();

    let alert = Alert {
      id: Default::default(),
      ts,
      resolved: true,
      level: SeverityLevel::Ok,
      target: update.target.clone(),
      data: AlertData::Test {
        id: alerter.id.clone(),
        name: alerter.name.clone(),
      },
      resolved_ts: Some(ts),
    };

    match send_alert_to_alerter(&alerter, &alert).await {
      Err(e) => {
        update.push_error_log("Test Alerter", format_serror(&e.into()))
      }
      Ok(AlertSendResult::Skipped(reason)) => update.push_error_log(
        "Test Alerter",
        format!("The test alert was NOT sent, because {reason}."),
      ),
      Ok(AlertSendResult::Sent) => update.push_simple_log(
        "Test Alerter",
        String::from(
          "Alert sent successfully. It should be visible at your alerting destination.",
        ),
      ),
    };

    update.finalize();
    update_update(update.clone()).await?;

    Ok(update)
  }
}
