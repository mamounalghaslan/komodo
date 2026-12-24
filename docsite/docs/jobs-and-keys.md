---
title: Jobs and keys
description: The two daily jobs, and the keys Core and the agents know each other by.
---

## The two jobs

| Job | Default time | What it does |
|---|---|---|
| Back up the database | 01:00 | [writes a backup](backup-and-restore.md) and deletes the oldest ones |
| Rotate server keys | 06:00 | gives every online server a new key |

In **Settings > Jobs** you can switch each on or off, change its time, run it now, and see how the last run went. Times are in Core's
time zone (`TZ` in `core.env`). If Core isn't running at that time, the run is skipped until the next day. It isn't made up for,
and nothing is sent about it, so look there now and then: it shows when the last run was.

Each run is an entry in **Updates**. A run that fails sends an [alert](alerts.md#job-failed), also one that was cut short because Core stopped.

## Server keys

Core and each agent prove who they are with a pair of keys, and each knows the other's public key. The daily job replaces the
agents' keys, so a stolen one soon stops working.

Some servers are skipped, and the entry in Updates names them:

- ones that are offline or switched off,
- ones with the daily rotation switched off in their **Config** tab,
- ones whose key is written directly in the agent's settings, or is in a file the agent can't write,
- agents older than 2.4,
- ones being scanned or cleaned up at that moment.

A server that was offline keeps its old key, and connects with it as before.

## Core's own key

Core's public key is in **Settings > Servers**, below the table. **Rotate** makes a new one and gives it to every server that is online.
You rarely need this: do it when somebody may have copied the old one.

Do it while all servers are online. Servers with **Monitored** switched off are left out too, so switch them on first. An agent that
missed it refuses Core afterwards, until you [make it forget the old key](connect-servers.md#when-the-agent-refuses-core).

## Your login

There is one account. **Settings > Account** changes the password, adds a second factor (an authenticator app or a passkey), and lists recent logins.

### When you can't log in

Whoever can run Docker on Core's machine can set a new password. If `docker ps -a` shows `komodo-core-1`, your install came from
Komodo 2.4: write that for `tegu-core-1`. The command asks for the password twice, and logs the account out everywhere:

```sh
docker exec -it tegu-core-1 core set-password admin
```

This switches off the second factor, app and passkey both:

```sh
docker exec -it tegu-core-1 core clear-2fa admin
```
