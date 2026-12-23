---
title: Alerts
description: Get a message when a disk fills up.
---

There is one kind of alert: a disk is filling up. **No alert is sent when a server goes offline.** The dashboard shows it, but a
server that can't be reached can't report a full disk either.

## When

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
- While a server is offline, its open alerts stay open.

Disks under **Ignore Disks** in the server's **Config** tab never alert.

For planned work, add a maintenance window in the same tab. No new alerts open for that server during it.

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

**Send a test** sends a message right away. If it doesn't arrive, the test's entry in **Updates** says why.

Addresses often hold a token, so they are stored encrypted, and hidden on the page.
