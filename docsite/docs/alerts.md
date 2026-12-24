---
title: Alerts
description: Get a message when a disk fills up, a server is offline, or a job fails.
---

There are three kinds of alert:

| Alert | When |
|---|---|
| Disk usage | a disk is filling up |
| Server offline | a server can't be reached for 3 minutes |
| Job failed | a [backup or key rotation](jobs-and-keys.md) failed |

Each is sent when it opens, and again when it is over. Open ones also show at the bell, at the top of every page.

## Disk usage

By default there is a warning at 75% and a critical alert at 95%, for each disk. Change these in **Alerts > Rules**,
under **All servers**. Below that, each server can have its own rule:

| Rule | Meaning |
|---|---|
| Global | follows the numbers for all servers |
| Custom | has its own numbers |
| Off | no disk alerts from this server |

- An alert opens when the disk is at or above the limit twice in a row, about 15 seconds apart. A short peak is ignored.
- When a warning becomes critical, you get another message.
- It closes when the disk is 5 points below the warning limit, so at 70% with the default. This keeps a disk at the limit from sending message
  after message.
- While a server is offline, its open disk alerts stay open.

Disks under **Ignore Disks** in the server's **Config** tab never alert.

## Server offline

The alert opens when Core couldn't reach a server for 3 minutes without a break. A short restart of the agent or of Core sends nothing.
It closes when the server answers again, and also when you switch off **Monitored** or delete the server.

Switch it off for all servers in **Alerts > Rules**, under **Other alerts**, or for one in the server's **Config** tab.

**Nothing is sent when Core itself is down**, or the machine it runs on. No other machine watches it.
If Core itself loses its network for longer than 3 minutes, every server it can no longer reach gets an alert: Core can't tell that from the servers being down.

If you close the alert by hand, there is no other one until the server has answered and goes offline again. Only a restart of Core may send one more.

## Job failed

You get a message for every failed run of a [daily job](jobs-and-keys.md), whether it was scheduled or started by hand. The alert
closes with the next run that works. Its details link to the entry in **Updates** with the log. Switch it off in the same place.

## Maintenance

For planned work, add a maintenance window in the server's **Config** tab. No new alerts open for that server during it. If it is still
offline afterwards, the alert opens then.

## Where to

Alerts are only shown on the page until you add a destination, in **Alerts > Rules** under **Send to**:

| Destination | Address |
|---|---|
| Slack | `https://hooks.slack.com/services/...` |
| Discord | `https://discord.com/api/webhooks/...` |
| ntfy | `https://ntfy.sh/topic`, or your own ntfy server |
| Pushover | `https://api.pushover.net/1/messages.json?token=...&user=...` |
| Web address | any address. It gets the alert as JSON, in a POST request |

Each one can be for all servers, only some, or all but some. This way a team's channel gets only the team's servers.
One for only some servers doesn't get the alerts about failed jobs, as those are about no server.

A destination from 2.4 may be limited to some kinds of alert. **Edit** says which ones it gets, and can change it to all.

**Send a test** sends a message right away. If it doesn't arrive, the test's entry in **Updates** says why.

Addresses often hold a token, so they are stored encrypted, and hidden on the page.
