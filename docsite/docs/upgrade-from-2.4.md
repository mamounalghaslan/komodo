---
title: Upgrade from 2.4
description: What changes, how to upgrade, and how to go back.
---

Upgrade Core first, and use it for a while with the 2.4 agents. Statistics, containers, logs, disk alerts and new keys all work with them.
Only scanning and cleanup need the new agent.

Upgrade the agents, one by one, once you are sure you want to stay. **Going back takes the agents back too**: Core 2.4 doesn't
understand a 3.0.0 agent.

From a version before 2.4, upgrade to 2.4 first.

## What goes away

- Stacks, deployments, builds, repos, swarms, procedures, actions and syncs. **What they deployed keeps running.**
- Terminals, and starting, stopping or restarting containers.
- The daily image prune. Nothing is deleted without a click any more.
- Alerts about anything but disks. That includes the alert for servers that can't be reached.
- All accounts but the administrator's, and logging in through GitHub, Google or OIDC.
- API keys, webhooks, variables, tags, and the `km` program.

If a script of yours calls the API or a webhook, or a schedule in Komodo does work you need, replace it first. Such calls get an error afterwards.

## What stays

Statistics, alerts and the entries in Updates stay, old kinds included. Servers, their keys and alert destinations stay too.
The upgrade converts these:

| In 2.4 | In 3.0.0 |
|---|---|
| Disk alerts off for a server | the rule **Off** |
| Disk alerts on, at 75% and 95% | the rule **Global** |
| Disk alerts on, at other limits | the rule **Custom**, with those limits |
| The procedures "Rotate Server Keys" and "Backup Core Database" | the two [daily jobs](jobs-and-keys.md), at the same time, if they ran once a day |
| Alert destinations only for kinds that are gone | kept, but switched off |
| Open alerts that aren't about disks | closed |
| Onboarding keys | switched off. Servers already connected don't need them |

Nothing is deleted. The data of removed features stays in the database, unused.

## Before you start

- **Copy the encryption key** and Core's key somewhere safe: `docker cp komodo-core-1:/config/keys ./komodo-keys`.
  Going back needs them.
- **Check the backup folder.** Core writes a backup before it changes anything, and stops if it can't. The bundled Compose file mounts
  `COMPOSE_KOMODO_BACKUPS_PATH` to `/backups`. With your own Compose file, make sure a folder that Core can write to is mounted there, or set
  `KOMODO_BACKUPS_FOLDER`. It needs room for a copy of the database.
- **Know a password.** Only the super admin can log in afterwards, or, without one, the other administrators. If you logged in through GitHub, Google or OIDC,
  you need `KOMODO_LOCAL_AUTH=true` and a [new password](#nobody-can-log-in).
- **Check `keep_updates_for_days`** (`KOMODO_KEEP_UPDATES_FOR_DAYS`), if you set it. Every entry in Updates older than that is now deleted.
  2.4 kept the latest one of each stack, build and so on. Unless you set it, everything is kept.
- [Build the files](install.md#1-build) and load `komodo-core.tar` and `komodo-agent.tar` on Core's machine.

## Upgrade Core

1. In your Compose file, change the image of `core`, and nothing else:

   ```yaml
     core:
       image: komodo-core:3.0.0
       pull_policy: never
   ```

   This is the same if your database is FerretDB or DocumentDB.

   If you take the new `mongo.compose.yaml` instead, look at its `mongo` image first. It names a major version, and MongoDB can't jump from any
   older one. This shows yours, while it runs:

   ```sh
   docker exec komodo-mongo-1 mongod --version
   ```

2. Stop the old Core, then start the new one. The commands on this page are for the bundled Compose file, use the one you start Core with:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env stop core
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env up -d core
   ```

3. Watch the log. With a large database the backup takes minutes. **The page doesn't answer until it is done**, so don't
   restart Core meanwhile:

   ```sh
   docker logs -f komodo-core-1
   ```

   `Upgraded the database to 3.0` means it is done.

4. Log in, and open the newest entry in **Updates**. It lists what was converted, which procedures and actions no longer run, and who can still log in.

5. Look at **Alerts > Rules** and **Settings > Jobs**, and check that they are what you want.

## Upgrade the agents

Do one, look at it on the dashboard, then do the others.

**With systemd**: copy `periphery`, `setup-periphery.py` and `periphery.config.toml` to the server and run, as root:

```sh
python3 setup-periphery.py --binary periphery
```

Your settings, keys and service file stay. Add `--user` if you installed it with that. The 2.4 program is kept as `periphery.previous`.

**In a container**: load `komodo-agent.tar` there, change the image in the Compose file, and run your `docker compose ... up -d`:

```yaml
  periphery:
    image: komodo-agent:3.0.0
    pull_policy: never
```

## Clean up the settings

Old settings files keep working. Settings of removed features, such as terminals, git accounts, builders or `[secrets]`, are ignored: Core and the agent log a warning for each one
in a **file**. In an `.env` file they are ignored without a warning.

If you have a `komodo.cli.toml`, Core still takes `backups_folder` and `max_backups` from it, when they aren't set anywhere else. The log says so.
Move them into Core's settings, then delete that file.

## If Core doesn't start

`docker logs komodo-core-1` has the reason.

**`Failed to upgrade the database`** comes with what went wrong. If the backup failed, nothing was changed: fix the folder and start Core again. If a later step failed,
start it again too. Steps already done aren't repeated.

**`Another Core is upgrading this database`** appears when Core was killed during the upgrade. It takes over after 30 seconds by itself. The same can happen
on a database restored from the backup below.

### Nobody can log in

The log says so, with the command to set a password:

```sh
docker exec -it komodo-core-1 core set-password admin
```

If nobody is left who may log in, enable the account in the database. The account needs both `enabled` and `super_admin`:

```sh
docker compose -p komodo -f komodo/mongo.compose.yaml \
  --env-file komodo/core.env --env-file komodo/periphery.env \
  exec mongo sh -c 'mongosh -u "$MONGO_INITDB_ROOT_USERNAME" -p "$MONGO_INITDB_ROOT_PASSWORD" komodo \
  --authenticationDatabase admin --eval "db.User.updateOne({username: \"admin\"}, {\$set: {enabled: true, super_admin: true}})"'
```

## Go back to 2.4

2.4 can't read the upgraded database, so going back means restoring the backup from before the upgrade. It is in the backup folder, in
`before-3.0.0`, and is never deleted by Komodo. (If you upgraded more than once, there are also `before-3.0.0-2` and so on.)

What was recorded since the upgrade stays in the 3.0.0 database and doesn't come back with you.

1. Stop Core:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env stop core
   ```

2. Restore the backup **with the 3.0.0 image**, into a new database. This also takes over the servers' current keys, which have changed since:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env \
     run --rm core core restore --into komodo_2_4 --folder before-3.0.0
   ```

3. In `core.env`, point Core at it, and put back the settings you removed:

   ```sh
   KOMODO_DATABASE_DB_NAME=komodo_2_4
   ```

4. Put the old image back into the Compose file, and take out `pull_policy: never`:

   ```yaml
     core:
       image: ghcr.io/moghtech/komodo-core:2.4.0
   ```

5. If you changed the encryption key since the upgrade, put the old one back:

   ```sh
   docker cp komodo-keys/encryption.key komodo-core-1:/config/keys/
   ```

6. Put the 2.4 agent back on every server where you upgraded it. Core 2.4 shows a server with a 3.0.0 agent as not OK.

   With systemd, as root, if you upgraded that agent only once:

   ```sh
   mv /usr/local/bin/periphery.previous /usr/local/bin/periphery && systemctl restart periphery
   ```

   In a container, put the old image back, without `pull_policy: never`, and run your `docker compose ... up -d`:

   ```yaml
     periphery:
       image: ghcr.io/moghtech/komodo-periphery:2.4.0
   ```

7. Start Core with the `up -d core` command from above. The servers connect by themselves.

Old onboarding keys work again after this. Switch off the ones you don't need.

To upgrade again later, use the same steps. Core then makes another backup.
