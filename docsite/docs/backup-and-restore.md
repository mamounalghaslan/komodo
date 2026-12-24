---
title: Backup and restore
description: Where the backups are, what isn't in them, and how to get one back.
---

## The backups

Core backs up its database every night at 01:00, to `/etc/komodo/backups` on its machine
(`COMPOSE_KOMODO_BACKUPS_PATH` in `core.env`). Each backup is a folder named by its time, such as `2026-12-23_01-00-00`.
The statistics are in one file beside them, `Stats.gz`, which each backup replaces.

The newest 14 are kept (`KOMODO_MAX_BACKUPS`). A failed backup shows as failed in **Settings > Jobs**, and never pushes out a
good one.

A document with broken text in it can't be backed up and is left out. The backup then shows as failed too, but it has everything else and counts as
complete. The file `SKIPPED` in its folder says what is missing.

Only root can read the files. **Copy them to another machine too**: they don't help when this disk breaks.

## Keep the keys

The backups don't hold the two keys Core has as files:

| File | Without it |
|---|---|
| `encryption.key` | alert addresses and the second factor in the database can't be read |
| `core.key` | every agent refuses the new Core |

Copy them once, and again after you change one. Keep them away from the backups, as together they give everything away:

```sh
keys=komodo-keys-$(date +%F)
mkdir -m 700 $keys && docker cp komodo-core-1:/config/keys/. $keys
```

This makes a folder with today's date, such as `komodo-keys-2026-12-23`. Use its name in the commands below. If there is one from today already, it
stops: rename that one first, it may hold an older key.

**A key you wrote into the settings isn't among these files**, for example `KOMODO_ENCRYPTION_KEY` in `core.env`, or `encryption_key` in a
`config.toml` of your own. Then the settings are the only copy: save them too, in the same folder and readable only by you:

```sh
keys=komodo-keys-$(date +%F)
cp komodo/*.env komodo/*.yaml $keys/ && chmod 600 $keys/*.env $keys/*.yaml
```

Do the same with your `config.toml`.

## Restore a backup

A restore only writes into an empty database, so nothing is overwritten. You restore into a new name, then point Core at it. In
these commands, `komodo_restored` is that name: choose any.

1. Stop Core:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env stop core
   ```

2. Restore the newest complete backup:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env \
     run --rm core core restore --into komodo_restored
   ```

   For another one, add `--folder` and its name, such as `--folder 2026-12-20_01-00-00`. If documents are missing in the backup, the
   output warns of it and says from which collections. An older backup may still have them.
   If the restore finishes with errors, the database is usable apart from what it lists, and running it again gives the same result.

3. Put the new name into `komodo/core.env`:

   ```sh
   KOMODO_DATABASE_DB_NAME=komodo_restored
   ```

4. Start Core:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env up -d core
   ```

The server keys change daily, so the ones in the backup are out of date. The restore takes the current ones from the old database.
If it can't, it lists the servers: each then shows **Invalid Pubkey**, and you
[confirm its key](connect-servers.md#when-core-refuses-the-key).

The old database stays as it was. Delete it yourself once you are sure.

## Move to another machine

1. On the old machine, run **Back up the database** in **Settings > Jobs**, [copy the keys](#keep-the-keys), and then stop Core, as above. Two
   running Cores would fight over the servers.
2. Install Core on the new machine as in [Install](install.md), up to step 3, with the old `core.env`. Don't start it. If there is a line
   `KOMODO_DATABASE_DB_NAME` from an earlier restore, remove it.
3. Copy the backup folder, with `Stats.gz`, to the same path there, and the folder with the keys next to `komodo`.
4. Put the two keys in place before Core makes its own:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env create core
   docker cp komodo-keys-2026-12-23/core.key komodo-core-1:/config/keys/
   docker cp komodo-keys-2026-12-23/encryption.key komodo-core-1:/config/keys/
   ```

   A key you wrote into the settings has no file: leave out its line, and take over those settings instead.

5. Restore as in step 2 above, but into the name `komodo`. It is the default and still empty, so `core.env` needs no change.
6. Start everything, and confirm the servers' keys. If Core's address changed, change it in each agent's settings too.

## Change the encryption key

Core encrypts secrets in the database with the key in `encryption.key`. To replace it:

1. [Copy the keys](#keep-the-keys), if you haven't. Then rename the file:

   ```sh
   docker exec komodo-core-1 mv --update=none-fail /config/keys/encryption.key /config/keys/encryption.old.key
   ```

   It says `not replacing` if there is an `encryption.old.key` from an earlier change. When you have a copy of that one, delete it and try again.

2. Add this to `core.env`:

   ```sh
   KOMODO_LAST_ENCRYPTION_KEY_FILE=/config/keys/encryption.old.key
   ```

3. Run the `up -d core` command from above. Core makes a new key and encrypts everything with it. When its log says
   `Re-encrypting the Updates done`, remove the line again.

4. [Copy the new key](#keep-the-keys) somewhere safe.

Keep the old key as long as you keep backups from before.
