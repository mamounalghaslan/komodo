//! The alert for a Server which can't be reached.

use std::{collections::HashMap, sync::Mutex};

use anyhow::Context as _;
use database::mungos::{find::find_collect, mongodb::bson::doc};
use komodo_client::entities::{
  _Serror, ResourceTarget,
  alert::{Alert, AlertData, SeverityLevel},
  komodo_timestamp, optional_string,
  server::{Server, ServerState},
};

use crate::{
  alert::send_alerts,
  helpers::maintenance::is_in_maintenance,
  state::{CachedServerStatus, db_client},
};

use super::{AlertChanges, reason::short_reason};

/// How long a Server has to be unreachable without a break. The
/// update of an agent, the rotation of its key and a restart of Core
/// take less.
const OFFLINE_AFTER_MS: i64 = 3 * 60 * 1000;

/// The outage of a Server.
#[derive(Clone, Copy)]
struct Outage {
  /// The first failed poll this Core saw, as a Unix timestamp in
  /// milliseconds.
  since: i64,
  /// Whether it had its alert. When an admin closes that one, there is
  /// no other until the Server answered. Not known after a restart of
  /// Core, unless the alert is still open.
  alerted: bool,
}

/// The outages of the unreachable Servers, by id.
#[derive(Default)]
pub struct Outages(Mutex<HashMap<String, Outage>>);

impl Outages {
  /// Takes in the result of a poll, of all Servers.
  pub fn track<'a>(
    &self,
    ts: i64,
    statuses: impl Iterator<Item = &'a CachedServerStatus>,
  ) {
    let mut outages = self.0.lock().unwrap();
    *outages = statuses
      .filter(|status| status.state == ServerState::NotOk)
      .map(|status| {
        let mut outage =
          outages.get(&status.id).copied().unwrap_or(Outage {
            since: ts,
            alerted: false,
          });
        // If the clock was set back, the count starts again.
        outage.since = outage.since.min(ts);
        (status.id.clone(), outage)
      })
      .collect();
  }

  /// Whether the Server is offline for long enough, and this outage
  /// had no alert yet.
  fn needs_alert(&self, server_id: &str, ts: i64) -> bool {
    self.0.lock().unwrap().get(server_id).is_some_and(|outage| {
      !outage.alerted && ts - outage.since >= OFFLINE_AFTER_MS
    })
  }

  fn set_alerted(&self, server_id: &str, alerted: bool) {
    if let Some(outage) = self.0.lock().unwrap().get_mut(server_id) {
      outage.alerted = alerted;
    }
  }

  /// To be called with new alerts once they are stored.
  pub fn alerts_opened(&self, alerts: &[Alert]) {
    for alert in alerts {
      if let AlertData::ServerUnreachable { id, .. } = &alert.data {
        self.set_alerted(id, true);
      }
    }
  }
}

/// What this poll does with the offline alert of `server`. `enabled`
/// is the switch for all Servers.
pub fn check_server(
  ts: i64,
  server: &Server,
  status: &CachedServerStatus,
  enabled: bool,
  open: Option<&Alert>,
  outages: &Outages,
  changes: &mut AlertChanges,
) {
  let enabled = enabled && server.config.send_unreachable_alerts;
  let monitored =
    server.config.enabled && status.state != ServerState::Disabled;

  let Some(open) = open else {
    if enabled
      && monitored
      && status.state == ServerState::NotOk
      && outages.needs_alert(&server.id, ts)
      // Opens after the window if it is still offline.
      && !is_in_maintenance(&server.config.maintenance_windows, ts)
    {
      changes.open.push(Alert {
        id: Default::default(),
        ts,
        resolved: false,
        resolved_ts: None,
        level: SeverityLevel::Critical,
        target: ResourceTarget::Server(server.id.clone()),
        data: AlertData::ServerUnreachable {
          id: server.id.clone(),
          name: server.name.clone(),
          region: optional_string(&server.config.region),
          err: status.err.as_ref().map(shown_error),
          unwatched: false,
        },
      });
    }
    return;
  };

  // Also when it is closed here: if the server is watched again while
  // still offline, the alert opens again.
  outages.set_alerted(&server.id, enabled && monitored);

  if !enabled {
    // Switched off by the admin, who needs no message about it.
    changes.close.push((closed(open, server, false), false));
  } else if !monitored {
    changes.close.push((closed(open, server, true), true));
  } else if status.state == ServerState::Ok {
    changes.close.push((closed(open, server, false), true));
  }
}

/// The error as the alert says it: what failed, and the cause at its
/// end, both without secrets ([short_reason]).
fn shown_error(e: &_Serror) -> _Serror {
  _Serror {
    error: short_reason(&e.error),
    trace: e
      .trace
      .last()
      .map(|e| short_reason(e))
      .into_iter()
      .collect(),
  }
}

/// The alert as the message which closes it says it.
fn closed(alert: &Alert, server: &Server, unwatched: bool) -> Alert {
  Alert {
    data: AlertData::ServerUnreachable {
      id: server.id.clone(),
      name: server.name.clone(),
      region: optional_string(&server.config.region),
      err: None,
      unwatched,
    },
    ..alert.clone()
  }
}

/// The alert of a Server which is gone, as the message which closes it
/// says it.
pub fn of_deleted(alert: &Alert) -> Alert {
  let mut alert = alert.clone();
  if let AlertData::ServerUnreachable { err, unwatched, .. } =
    &mut alert.data
  {
    *err = None;
    *unwatched = true;
  }
  alert
}

/// Closes the open alerts of a Server which is being deleted, and tells
/// the destinations about the one that it is offline. To be called
/// before the Server is taken out of the destinations.
pub async fn server_deleted(server: &Server) -> anyhow::Result<()> {
  let alerts = &db_client().alerts;
  // Not the resolved ones: they are kept from when they were resolved.
  let open = doc! {
    "resolved": false,
    "target.type": "Server",
    "target.id": &server.id,
  };
  let mut offline = open.clone();
  offline.insert("data.type", "ServerUnreachable");
  let offline = find_collect(alerts, offline, None)
    .await
    .context("Failed to get the open alerts of the server from db")?;

  let ts = komodo_timestamp();
  alerts
    .update_many(
      open,
      doc! { "$set": { "resolved": true, "resolved_ts": ts } },
    )
    .await
    .context("failed to close deleted server alerts")?;

  // Only once they are closed.
  let closed = offline
    .iter()
    .map(|alert| Alert {
      level: SeverityLevel::Ok,
      resolved: true,
      resolved_ts: Some(ts),
      ..closed(alert, server, true)
    })
    .collect::<Vec<_>>();
  send_alerts(&closed).await;
  Ok(())
}

#[cfg(test)]
mod tests {
  use komodo_client::entities::{
    MaintenanceScheduleType, MaintenanceWindow,
  };

  use super::*;

  const TS: i64 = 1_700_000_000_000;
  const MINUTE: i64 = 60_000;

  fn server() -> Server {
    let mut server = Server {
      id: String::from("server-1"),
      name: String::from("web-1"),
      ..Default::default()
    };
    server.config.enabled = true;
    server
  }

  fn status(state: ServerState) -> CachedServerStatus {
    let offline = state == ServerState::NotOk;
    CachedServerStatus {
      id: String::from("server-1"),
      state,
      err: offline.then(|| mogh_error::Serror {
        error: String::from(
          "Failed to connect | url: wss://me:secret@host:8120/",
        ),
        trace: vec![
          String::from("internal"),
          String::from("Connection refused (os error 111)"),
        ],
      }),
      ..Default::default()
    }
  }

  /// A Core, with the polls it made.
  struct Polls {
    server: Server,
    enabled: bool,
    outages: Outages,
    open: Option<Alert>,
  }

  /// What a poll did.
  #[derive(Debug, PartialEq)]
  enum Did {
    Nothing,
    Opened,
    Closed { sent: bool, unwatched: bool },
  }
  use Did::*;

  impl Polls {
    fn new() -> Polls {
      Polls {
        server: server(),
        enabled: true,
        outages: Default::default(),
        open: None,
      }
    }

    /// The poll `minutes` after the first.
    fn poll(&mut self, minutes: f64, state: ServerState) -> Did {
      let ts = TS + (minutes * MINUTE as f64) as i64;
      let status = status(state);
      let mut changes = AlertChanges::default();
      self.outages.track(ts, [&status].into_iter());
      check_server(
        ts,
        &self.server,
        &status,
        self.enabled,
        self.open.as_ref(),
        &self.outages,
        &mut changes,
      );
      assert!(changes.update.is_empty());
      match (changes.open.pop(), changes.close.pop()) {
        (None, None) => Nothing,
        (Some(alert), None) => {
          self.outages.alerts_opened(std::slice::from_ref(&alert));
          self.open = Some(alert);
          Opened
        }
        (None, Some((alert, sent))) => {
          self.open = None;
          let AlertData::ServerUnreachable { err, unwatched, .. } =
            alert.data
          else {
            panic!("expected ServerUnreachable");
          };
          assert!(err.is_none());
          Closed { sent, unwatched }
        }
        _ => panic!("both opened and closed"),
      }
    }
  }

  const BACK: Did = Closed {
    sent: true,
    unwatched: false,
  };
  const SILENT: Did = Closed {
    sent: false,
    unwatched: false,
  };

  use ServerState::{Disabled, NotOk, Ok};

  #[test]
  fn opens_after_three_minutes_and_closes_when_it_answers() {
    let mut polls = Polls::new();
    assert_eq!(polls.poll(0.0, Ok), Nothing);
    for minutes in [0.25, 0.5, 1.0, 2.0, 3.0, 3.24] {
      assert_eq!(polls.poll(minutes, NotOk), Nothing, "{minutes}");
    }
    assert_eq!(polls.poll(3.25, NotOk), Opened);
    let alert = polls.open.clone().unwrap();
    assert_eq!(alert.level, SeverityLevel::Critical);
    assert_eq!(
      alert.target,
      ResourceTarget::Server(String::from("server-1"))
    );
    let AlertData::ServerUnreachable { name, err, .. } = alert.data
    else {
      panic!("expected ServerUnreachable");
    };
    assert_eq!(name, "web-1");
    // Why, without the login in the address and the errors between.
    let err = err.unwrap();
    assert_eq!(
      err.error,
      "Failed to connect | url: wss://host:8120/"
    );
    assert_eq!(err.trace, ["Connection refused (os error 111)"]);

    assert_eq!(polls.poll(3.5, NotOk), Nothing);
    assert_eq!(polls.poll(60.0, NotOk), Nothing);
    assert_eq!(polls.poll(60.25, Ok), BACK);
    assert_eq!(polls.poll(60.5, Ok), Nothing);
  }

  /// It is time that counts: polls can be minutes apart.
  #[test]
  fn the_number_of_polls_does_not_count() {
    let mut polls = Polls::new();
    assert_eq!(polls.poll(0.0, NotOk), Nothing);
    assert_eq!(polls.poll(5.0, NotOk), Opened);
  }

  #[test]
  fn an_answer_starts_the_count_again() {
    let mut polls = Polls::new();
    for minutes in [0.0, 2.0] {
      assert_eq!(polls.poll(minutes, NotOk), Nothing);
    }
    assert_eq!(polls.poll(2.5, Ok), Nothing);
    for minutes in [3.0, 4.0, 5.9] {
      assert_eq!(polls.poll(minutes, NotOk), Nothing);
    }
    assert_eq!(polls.poll(6.0, NotOk), Opened);
  }

  /// A restarted Core counts anew, and knows the open alert.
  #[test]
  fn a_restart_of_core_neither_raises_nor_repeats() {
    let mut polls = Polls::new();
    polls.poll(0.0, NotOk);
    polls.poll(2.9, NotOk);
    polls.outages = Default::default();
    assert_eq!(polls.poll(3.1, NotOk), Nothing);
    assert_eq!(polls.poll(3.4, Ok), Nothing);

    polls.poll(10.0, NotOk);
    assert_eq!(polls.poll(13.0, NotOk), Opened);
    polls.outages = Default::default();
    for minutes in [14.0, 17.0, 20.0] {
      assert_eq!(polls.poll(minutes, NotOk), Nothing);
    }
    polls.outages = Default::default();
    assert_eq!(polls.poll(21.0, Ok), BACK);
  }

  #[test]
  fn maintenance_holds_it_back() {
    let mut polls = Polls::new();
    polls.server.config.maintenance_windows =
      vec![MaintenanceWindow {
        name: String::from("always"),
        description: String::new(),
        schedule_type: MaintenanceScheduleType::Daily,
        day_of_week: String::new(),
        date: String::new(),
        hour: 0,
        minute: 0,
        duration_minutes: 24 * 60,
        timezone: String::from("UTC"),
        enabled: true,
      }];
    for minutes in [0.0, 3.0, 30.0] {
      assert_eq!(polls.poll(minutes, NotOk), Nothing);
    }
    // Over, and still offline.
    let windows =
      std::mem::take(&mut polls.server.config.maintenance_windows);
    assert_eq!(polls.poll(30.25, NotOk), Opened);
    // An open one still closes during a window.
    polls.server.config.maintenance_windows = windows;
    assert_eq!(polls.poll(31.0, NotOk), Nothing);
    assert_eq!(polls.poll(32.0, Ok), BACK);
  }

  /// The one for all servers, and the server's own.
  #[test]
  fn each_switch_turns_it_off() {
    let switches: [fn(&mut Polls, bool); 2] = [
      |polls, on| polls.enabled = on,
      |polls, on| polls.server.config.send_unreachable_alerts = on,
    ];
    for switch in switches {
      let mut polls = Polls::new();
      switch(&mut polls, false);
      assert_eq!(polls.poll(0.0, NotOk), Nothing);
      assert_eq!(polls.poll(5.0, NotOk), Nothing);
      // Offline for long already.
      switch(&mut polls, true);
      assert_eq!(polls.poll(5.25, NotOk), Opened);
      // The admin, who switched it off, needs no message.
      switch(&mut polls, false);
      assert_eq!(polls.poll(5.5, NotOk), SILENT);
      assert_eq!(polls.poll(5.75, NotOk), Nothing);
      // Closed by Core, not by hand: on again, it opens again.
      switch(&mut polls, true);
      assert_eq!(polls.poll(6.0, NotOk), Opened);
    }
  }

  /// One alert per outage: the admin who closed it knows.
  #[test]
  fn closed_by_hand_it_stays_closed_until_the_server_answers() {
    let mut polls = Polls::new();
    polls.poll(0.0, NotOk);
    assert_eq!(polls.poll(3.0, NotOk), Opened);
    polls.open = None;
    for minutes in [3.25, 4.0, 60.0] {
      assert_eq!(polls.poll(minutes, NotOk), Nothing, "{minutes}");
    }
    // Nor by switching the alert off and on.
    polls.enabled = false;
    assert_eq!(polls.poll(60.25, NotOk), Nothing);
    polls.enabled = true;
    assert_eq!(polls.poll(60.5, NotOk), Nothing);
    // No message about an alert which is closed.
    assert_eq!(polls.poll(61.0, Ok), Nothing);
    // The next outage.
    assert_eq!(polls.poll(62.0, NotOk), Nothing);
    assert_eq!(polls.poll(65.0, NotOk), Opened);

    // One closed by hand after a restart of Core, which didn't open
    // it itself.
    polls.outages = Default::default();
    assert_eq!(polls.poll(66.0, NotOk), Nothing);
    polls.open = None;
    assert_eq!(polls.poll(70.0, NotOk), Nothing);
  }

  #[tokio::test]
  #[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
  async fn close_alert_ends_the_messages_of_an_outage() {
    use std::{sync::Arc, time::Duration};

    use komodo_client::{
      api::write::CloseAlert, entities::user::system_user,
    };
    use mogh_resolver::Resolve as _;

    use crate::{
      alert::tests::{insert_alerter, test_endpoint},
      monitor::alert::check_alerts,
      state::server_status_cache,
    };

    crate::encryption::init_test_keys();
    let db =
      crate::state::init_test_db_client("offline_closed").await;
    let endpoint = test_endpoint(vec![], Duration::ZERO).await;
    insert_alerter(&endpoint.url, |_| {}).await;
    let mut server = server();
    server.id = database::bson::oid::ObjectId::new().to_hex();
    db.servers.insert_one(&server).await.unwrap();
    let poll = async |minutes: i64, state: ServerState| {
      let status = CachedServerStatus {
        id: server.id.clone(),
        ..status(state)
      };
      server_status_cache()
        .insert(server.id.clone(), Arc::new(status))
        .await;
      check_alerts(TS + minutes * MINUTE).await;
    };

    poll(0, NotOk).await;
    poll(3, NotOk).await;
    let [sent] = endpoint.sent(1).await.try_into().unwrap();
    // Right away, before Core sees the open alert.
    CloseAlert { id: sent.id }
      .resolve(&crate::api::write::WriteArgs {
        user: system_user().to_owned(),
      })
      .await
      .unwrap();
    poll(4, NotOk).await;
    poll(5, Ok).await;
    endpoint.sent(1).await;
    assert_eq!(db.alerts.count_documents(doc! {}).await.unwrap(), 1);
    poll(6, NotOk).await;
    poll(9, NotOk).await;
    endpoint.sent(2).await;
    db.db.drop().await.unwrap();
  }

  #[test]
  fn a_server_which_is_not_monitored_has_none() {
    let mut polls = Polls::new();
    polls.poll(0.0, NotOk);
    assert_eq!(polls.poll(3.0, NotOk), Opened);
    polls.server.config.enabled = false;
    // Whether or not the switch reached the status yet.
    let open = polls.open.clone();
    for state in [NotOk, Disabled] {
      polls.open = open.clone();
      assert_eq!(
        polls.poll(3.25, state),
        Closed {
          sent: true,
          unwatched: true
        }
      );
    }
    assert_eq!(polls.poll(3.5, Disabled), Nothing);
    assert_eq!(polls.poll(9.0, Disabled), Nothing);
    // Back on: counted from then.
    polls.server.config.enabled = true;
    assert_eq!(polls.poll(9.25, NotOk), Nothing);
    assert_eq!(polls.poll(12.0, NotOk), Nothing);
    assert_eq!(polls.poll(12.25, NotOk), Opened);
  }
}
