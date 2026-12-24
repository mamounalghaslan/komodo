---
title: Backup and restore
description: Where the backups are, what isn't in them, and how to get one back.
---

**Does `docker ps -a` on Core's machine show `komodo-core-1`?** Then your install came from Komodo 2.4: read `komodo` for `tegu` on this page, so
`-p komodo`, `komodo-core-1`, `/etc/komodo/backups`, and your own folder for `tegu/`.
[With `-p tegu`, Docker would start a second, empty install](upgrade-from-2.4.md#old-and-new-names).

## The backups

Core backs up its database every night at 01:00, to `/etc/tegu/backups` on its machine
(`COMPOSE_TEGU_BACKUPS_PATH` in `core.env`). Each backup is a folder named by its time, such as `2026-12-23_01-00-00`.
The statistics are in one file beside them, `Stats.gz`, which each backup replaces.

The newest 14 are kept (`TEGU_MAX_BACKUPS`). A failed backup shows as failed in **Settings > Jobs**, and never pushes out a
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
keys=tegu-keys-$(date +%F)
mkdir -m 700 $keys && docker cp tegu-core-1:/config/keys/. $keys
```

This makes a folder with today's date, such as `tegu-keys-2026-12-23`. Use its name in the commands below. If there is one from today already, it
stops: rename that one first, it may hold an older key.

**A key you wrote into the settings isn't among these files**, for example `TEGU_ENCRYPTION_KEY` in `core.env`, or `encryption_key` in a
`config.toml` of your own. Then the settings are the only copy: save them too, in the same folder and readable only by you:

```sh
keys=tegu-keys-$(date +%F)
cp tegu/*.env tegu/*.yaml $keys/ && chmod 600 $keys/*.env $keys/*.yaml
```

Do the same with your `config.toml`.

## Restore a backup

A restore only writes into an empty database, so nothing is overwritten. You restore into a new name, then point Core at it. In
these commands, `tegu_restored` is that name: choose any.

1. Stop Core:

   ```sh
   docker compose -p tegu -f tegu/mongo.compose.yaml \
     --env-file tegu/core.env --env-file tegu/periphery.env stop core
   ```

2. Restore the newest complete backup:

   ```sh
   docker compose -p tegu -f tegu/mongo.compose.yaml \
     --env-file tegu/core.env --env-file tegu/periphery.env \
     run --rm core core restore --into tegu_restored
   ```

   For another one, add `--folder` and its name, such as `--folder 2026-12-20_01-00-00`. If documents are missing in the backup, the
   output warns of it and says from which collections. An older backup may still have them.
   If the restore finishes with errors, the database is usable apart from what it lists, and running it again gives the same result.

3. Put the new name into `tegu/core.env`:

   ```sh
   TEGU_DATABASE_DB_NAME=tegu_restored
   ```

   If the file has a line `KOMODO_DATABASE_DB_NAME`, delete that one. With two different names, Core refuses to start.

4. Start Core:

   ```sh
   docker compose -p tegu -f tegu/mongo.compose.yaml \
     --env-file tegu/core.env --env-file tegu/periphery.env up -d core
   ```

The server keys change daily, so the ones in the backup are out of date. The restore takes the current ones from the old database.
If it can't, it lists the servers, and they keep the key from the backup. If one of them then shows **Invalid Pubkey** on its page, its agent has
another key by now, and you [confirm it](connect-servers.md#when-core-refuses-the-key).

The old database stays as it was. Delete it yourself once you are sure.

## Move to another machine

1. On the old machine, run **Back up the database** in **Settings > Jobs**, [copy the keys](#keep-the-keys), and then stop Core, as above. Two
   running Cores would fight over the servers.
2. Install Core on the new machine as in [Install](install.md), up to step 3, but with the old `core.env`, `periphery.env` and
   `mongo.compose.yaml` in the folder `tegu`: they belong together. If a setting in them ends in `_FILE`, copy its file too, to where the
   Compose file looks for it, also if it holds the encryption key. Only the two key files from `/config/keys` come later, in step 4.
   Don't start it. If `core.env` has a line `TEGU_DATABASE_DB_NAME` or
   `KOMODO_DATABASE_DB_NAME` from an earlier restore, remove it. From here on, the names on this page are right for every install.
3. Copy the backup folder, with `Stats.gz`, to the same path there, and the folder with the keys next to `tegu`.
4. Put the two keys in place before Core makes its own:

   ```sh
   docker compose -p tegu -f tegu/mongo.compose.yaml \
     --env-file tegu/core.env --env-file tegu/periphery.env create core
   docker cp tegu-keys-2026-12-23/core.key tegu-core-1:/config/keys/
   docker cp tegu-keys-2026-12-23/encryption.key tegu-core-1:/config/keys/
   ```

   A key you wrote into the settings has no file: leave out its line, and take over those settings instead.

5. Restore as in step 2 above, but into the name `komodo`. That is the default name of the database, and it is still empty, so
   `core.env` needs no change.
6. Start everything, and confirm the key of each server that shows **Invalid Pubkey**, such as the one of the new agent beside Core. If Core's
   address changed, change it in each agent's settings too.

The install is called `tegu` from now on, also if it came from Komodo 2.4: `docker ps -a` shows `tegu-core-1`, and you start it with `-p tegu`. Only the
folders named in its settings stay, such as `/etc/komodo/backups`.

## Change the encryption key

Core encrypts secrets in the database with the key in `encryption.key`. To replace it:

1. [Copy the keys](#keep-the-keys), if you haven't. Then rename the file:

   ```sh
   docker exec tegu-core-1 mv --update=none-fail /config/keys/encryption.key /config/keys/encryption.old.key
   ```

   It says `not replacing` if there is an `encryption.old.key` from an earlier change. When you have a copy of that one, delete it and try again.

2. Add this to `core.env`:

   ```sh
   TEGU_LAST_ENCRYPTION_KEY_FILE=/config/keys/encryption.old.key
   ```

3. Run the `up -d core` command from above. Core makes a new key and encrypts everything with it. When its log says
   `Re-encrypting the Updates done`, remove the line again.

4. [Copy the new key](#keep-the-keys) somewhere safe.

Keep the old key as long as you keep backups from before.
