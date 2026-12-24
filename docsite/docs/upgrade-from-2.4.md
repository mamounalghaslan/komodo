---
title: Upgrade from Komodo 2.4
description: What changes, how to upgrade, and how to go back.
---

This is how you get from Komodo 2.4 to Tegu 3.0.0. It is the same program with a new name and [fewer features](#what-goes-away). Your servers, keys,
settings and history stay.

Upgrade Core first, and use it for a while with the 2.4 agents. Statistics, containers, logs, disk alerts and new keys all work with them.
Only scanning and cleanup need the new agent.

Upgrade the agents, one by one, once you are sure you want to stay. **Going back takes the agents back too**: Core 2.4 doesn't
understand a 3.0.0 agent.

From a version before 2.4, upgrade to 2.4 first.

## Old and new names

**You only change the lines for the image**, `image:` and `pull_policy:`. Everything else in your install keeps its old name:

| | A new install of Tegu | Yours, after the upgrade |
|---|---|---|
| Images | `tegu-core`, `tegu-agent` | the same: change these lines |
| Compose project | `tegu` | `komodo` |
| Containers | `tegu-core-1`, `tegu-periphery-1` | `komodo-core-1`, `komodo-periphery-1` |
| Folder with the Compose file | `tegu` | the one you have, `komodo` on this page |
| Core's settings | `TEGU_...` | `KOMODO_...` still works. You can [rename them](#rename-the-settings) |
| Agent's settings, program and service | `PERIPHERY_...`, `periphery` | the same |
| Agent's folder | `/etc/tegu` | `/etc/komodo` |
| Name of the database | `komodo` | the same |

The commands on this page have your names, the other pages those of a new install.

**Start it with `-p komodo` as long as `docker ps -a` shows `komodo-core-1`.** Docker ties the database to the project's name: with `-p tegu`, it would start a
second, empty install next to yours. If that happened, your data is still there. Run the same command with `down` instead of `up -d`, then start yours again.
If the empty one ran past 01:00, it wrote a backup of its own into your backup folder, and its statistics over yours in `Stats.gz`: run
**Back up the database** in **Settings > Jobs** once, so that the newest backup is yours again.

If you chose another project name yourself, keep that one. The install is called `tegu` only after a
[move to another machine](backup-and-restore.md#move-to-another-machine).

What you will notice:

- Everyone has to log in once more.
- The entry in your authenticator app is still called Komodo, and keeps working.
- Your address, such as `komodo.example.com`, can stay. If you change it, passkeys have to be made again, as they belong to the address.
- The browser tab still says Komodo if `core.env` has the line `KOMODO_TITLE=Komodo`, as the one of 2.4 does. Delete that line, or put your own title in it.
  The same goes for `title = "Komodo"` in a `config.toml` of your own.
- If you send traces with OpenTelemetry and didn't set a name for them, they come from `Tegu` instead of `Komodo`.

## What goes away

- Stacks, deployments, builds, repos, swarms, procedures, actions and syncs. **What they deployed keeps running.**
- Terminals, and starting, stopping or restarting containers.
- The daily image prune. Nothing is deleted without a click any more.
- Alerts about anything but [disks, offline servers and failed jobs](alerts.md).
- All accounts but the administrator's.
- Every login but the one with a password: GitHub, Google, OIDC, API keys and signing keys. The password login is always on, `local_auth` does nothing any more.
- Webhooks, variables, tags, and the `km` program.

**Scripts that use the API are refused** afterwards, as their API keys no longer work. Calls to a webhook get an error too. If you need such a script,
or work that a schedule in Komodo does, replace it before you upgrade.

## What stays

Statistics, alerts and the entries in Updates stay, old kinds included. Servers, their keys and alert destinations stay too.
The upgrade converts these:

| In Komodo 2.4 | In Tegu 3.0.0 |
|---|---|
| Disk alerts off for a server | the rule **Off** |
| Disk alerts on, at 75% and 95% | the rule **Global** |
| Disk alerts on, at other limits | the rule **Custom**, with those limits |
| The procedures "Rotate Server Keys" and "Backup Core Database" | the two [daily jobs](jobs-and-keys.md), at the same time, if they ran once a day |
| The alert for a server that can't be reached | the same alert, after 3 minutes. Off for a server stays off |
| Alert destinations only for kinds that are gone | kept, but switched off |
| Alert destinations for some kinds that are left | still only for those. They don't get the new alert about a failed job until you [change it](alerts.md#where-to) |
| Open alerts that aren't about disks | closed. A server that is still offline gets a new one after 3 minutes |
| Onboarding keys | switched off. Servers already connected don't need them, even if the old key is still in the agent's settings. For a new server, [make a new key](connect-servers.md#1-make-a-key) |
| `[[NAME]]` in the address of an alert destination | the value of that variable or secret. See [`[secrets]`](#keep-secrets-for-the-first-start) |

Nothing is deleted. The data of removed features stays in the database, unused.

## Before you start

- **[Save what you need to go back](#save-these)**, below.
- **Check the backup folder.** Core writes a backup before it changes anything, and stops if it can't. The bundled Compose file mounts
  `COMPOSE_KOMODO_BACKUPS_PATH` to `/backups`. With your own Compose file, make sure a folder that Core can write to is mounted there, or set
  `KOMODO_BACKUPS_FOLDER`. It needs room for a copy of the database.
- **Know a password.** Only the super admin can log in afterwards, or, without one, the other administrators, and only with a password. If you logged in through
  GitHub, Google or OIDC, your account has none until you [set one](#set-a-password). You can do that before the upgrade or after it.
- **Keep `[secrets]`** in Core's `config.toml`, if you have it, until 3.0.0 [has started once](#keep-secrets-for-the-first-start).
- **Check `keep_updates_for_days`** (`KOMODO_KEEP_UPDATES_FOR_DAYS`), if you set it. Every entry in Updates older than that is now deleted.
  2.4 kept the latest one of each stack, build and so on. Unless you set it, everything is kept.
- **Don't change the encryption key** at the same start as the upgrade. [Change it](backup-and-restore.md#change-the-encryption-key) afterwards.

### Set a password

In 2.4, on Core's machine, with your username instead of `admin`. It asks for the password twice, without showing it, and then waits for Enter:

```sh
docker exec -it komodo-core-1 km set user admin password
```

It logs you out everywhere. An account that used GitHub, Google or OIDC can be given one too, whatever the help text of `km` says.

After the upgrade, the command is [another one](#nobody-can-log-in).

### Keep `[secrets]` for the first start

This is only for you if Core's `config.toml` has a section `[secrets]`. The address of an alert destination could refer to one of them, as `[[NAME]]`. The upgrade
puts the real value into the address, once, and reads it from that section.

The log of 3.0.0 calls `[secrets]` an unknown setting that is ignored. **Leave it there all the same** until the log says `Upgraded the database to 3.0`, also if
the first start fails. Then you can delete it.

Variables you made on the page need nothing. They are in the database, and the upgrade finds them there.

If a name can't be found, the address stays as it was, and the upgrade's entry in **Updates** names the destination. Set its address again.

### Save these

Each block below makes a new folder, and stops if there is one with that name. If that is from an earlier upgrade, rename it. If a block stops
later than that, something is missing in its folder: solve what it says, delete the folder it made, and run the whole block again.

On Core's machine, before the upgrade. If its agent isn't in a container, leave out `komodo-periphery-1`:

```sh
mkdir -m 700 komodo-2.4 &&
cp -p komodo/*.yaml komodo/*.env komodo-2.4/ &&
docker cp komodo-core-1:/config/keys/. komodo-2.4/keys &&
docker inspect -f '{{.Name}} {{.Config.Image}}' komodo-core-1 komodo-periphery-1 | tee komodo-2.4/image-names &&
docker save -o komodo-2.4/images.tar $(docker inspect -f '{{.Config.Image}}' komodo-core-1 komodo-periphery-1)
```

If you mount your own `config.toml` or `komodo.cli.toml` into a container, copy that into `komodo-2.4` too.

On every server with the agent as a service, as root:

```sh
mkdir -m 700 periphery-2.4 &&
cp -p /usr/local/bin/periphery /etc/komodo/periphery.config.toml periphery-2.4/
```

If it was installed with `--user`, do it as that user, with `~/.local/bin/periphery` and `~/.config/komodo/periphery.config.toml`.

On another server with the agent in a container, in the folder with its Compose file:

```sh
mkdir -m 700 periphery-2.4 &&
cp -p periphery.compose.yaml periphery.env periphery-2.4/ &&
docker cp periphery-periphery-1:/config/keys/. periphery-2.4/keys &&
docker inspect -f '{{.Config.Image}}' periphery-periphery-1 | tee periphery-2.4/image-name &&
docker save -o periphery-2.4/image.tar $(docker inspect -f '{{.Config.Image}}' periphery-periphery-1)
```

Copy its own `config.toml` too, if you mount one. The keys are only for an accident: they change daily, so going back doesn't use them.

## Upgrade Core

1. [Build the files](install.md#1-build). Copy only these to Core's machine. **Don't copy the `compose` folder**, it would overwrite your settings:

   ```sh
   ssh core-host mkdir -p tegu-3.0.0
   scp release/3.0.0/tegu-*.tar release/3.0.0/SHA256SUMS core-host:tegu-3.0.0/
   ```

2. On Core's machine, load the image right before the next steps. 2.4 deletes unused images every day, and would take this one too:

   ```sh
   (cd tegu-3.0.0 && grep tar SHA256SUMS | sha256sum -c && docker load -i tegu-core.tar)
   ```

3. In your Compose file, change the image of `core` and add `pull_policy: never` below it, and nothing else:

   ```yaml
     core:
       image: tegu-core:3.0.0
       pull_policy: never
   ```

   On an arm64 machine it is `tegu-core:3.0.0-arm64`, and `tegu-agent:3.0.0-arm64` for the agent.

   This is the same if your database is FerretDB or DocumentDB. Leave the `mongo` image as it is: MongoDB can't jump over major versions.

4. Stop the old Core, then start the new one. The commands on this page are for the bundled Compose file, use the one you start Core with:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env stop core
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env up -d core
   ```

5. Watch the log. With a large database the backup takes minutes. **The page doesn't answer until it is done**, so don't
   restart Core meanwhile:

   ```sh
   docker logs -f komodo-core-1
   ```

   `Upgraded the database to 3.0` means it is done.

6. Log in, and open the newest entry in **Updates**. It lists what was converted, which procedures and actions no longer run, and who can still log in. It also
   names the folder with the backup from before.

7. Look at **Alerts > Rules** and **Settings > Jobs**, and check that they are what you want.

## Upgrade the agents

Do one, look at it on the dashboard, then do the others. In **Cleanup**, don't delete the 2.4 images while you may still go back.

**With systemd**: copy `periphery`, `setup-periphery.py` and `periphery.config.toml` to the server and run, as root:

```sh
python3 setup-periphery.py --binary periphery
```

If the agent was installed with `--user`, run it **as that user, without root**, and with `--user`. As root it would install a second agent:

```sh
python3 setup-periphery.py --binary periphery --user
```

Log in as that user itself, for example with ssh: switching to the user with `su` or `sudo` isn't enough.

Your settings, keys and service file stay as and where they are. That also means that an old service file doesn't get the new line `RestartSec=5`, see
[The service file](connect-servers.md#the-service-file).

**In a container**: copy `tegu-agent.tar` there, `docker load -i` it, change the image in the Compose file, and run your `docker compose ... up -d`:

```yaml
  periphery:
    image: tegu-agent:3.0.0
    pull_policy: never
```

## Clean up the settings

Do this once the log has said `Upgraded the database to 3.0`, not before: the upgrade still reads [`[secrets]`](#keep-secrets-for-the-first-start).

Old settings files keep working. Settings of removed features, such as terminals, git accounts, builders or `local_auth`, are ignored. At startup, Core and the agent log
a warning for each one in a **file**, and one warning that names all of them in an `.env` file. You can delete what they name.

If you have a `komodo.cli.toml`, Core still takes `backups_folder` and `max_backups` from it, when they aren't set anywhere else. The log says so.
Move them into Core's settings, then delete that file.

### Rename the settings

You don't have to: `KOMODO_...` keeps working. If you want the new names, change `core.env` and the Compose file together, as the Compose file uses some of the
settings too:

```sh
sed -i 's/KOMODO_/TEGU_/g' komodo/core.env komodo/mongo.compose.yaml
```

If your files have other names or are in another folder, write those. Then check them, before you start anything:

```sh
docker compose -p komodo -f komodo/mongo.compose.yaml \
  --env-file komodo/core.env --env-file komodo/periphery.env config --quiet
```

This must print nothing. If it says that a variable is not set, or shows an error, one of the files still has the old name.

Then run your `docker compose -p komodo ... up -d` command again. If your own `config.toml` uses one of them, as `${KOMODO_...}`, change it there too.
Komodo 2.4 doesn't know the new names, so [going back](#go-back-to-24) needs the old files.

## If Core doesn't start

`docker logs komodo-core-1` has the reason.

**`Failed to upgrade the database`** comes with what went wrong. If the backup failed, nothing was changed: fix the folder and start Core again. If a later step failed,
start it again too. Steps already done aren't repeated. Don't delete settings the log calls ignored to solve this: they aren't the cause, and
[`[secrets]`](#keep-secrets-for-the-first-start) is still needed.

**`Another Core is upgrading this database`** appears when Core was killed during the upgrade. It takes over after 30 seconds by itself. The same can happen
on a database restored from the backup below.

### Nobody can log in

The log says so, with the command to set a password. Put your username instead of `admin`. It asks for the password twice, without showing it:

```sh
docker exec -it komodo-core-1 core set-password admin
```

You need no restart after it.

If the log says there is no enabled admin account, make one of the accounts the administrator in the database. It can't be a service user. Replace `admin`, and `komodo` if you
set another database name:

```sh
docker compose -p komodo -f komodo/mongo.compose.yaml \
  --env-file komodo/core.env --env-file komodo/periphery.env \
  exec mongo sh -c 'mongosh -u "$MONGO_INITDB_ROOT_USERNAME" -p "$MONGO_INITDB_ROOT_PASSWORD" komodo \
  --authenticationDatabase admin --eval "db.User.updateOne({username: \"admin\"}, {\$set: {enabled: true, super_admin: true}})"'
```

If your Compose file has FerretDB or DocumentDB, there is no service `mongo`. Run `mongosh` from MongoDB's image instead, while Core is running, as the login
comes from its container. If Core's Compose project isn't called `komodo`, change the network's name:

```sh
docker exec komodo-core-1 env | sed -nE 's/^(KOMODO|TEGU)_DATABASE_/DATABASE_/p' |
docker run --rm --env-file /dev/stdin --network komodo_default mongo:9 \
  sh -c 'mongosh "mongodb://$DATABASE_ADDRESS/komodo" -u "$DATABASE_USERNAME" -p "$DATABASE_PASSWORD" \
  --eval "db.User.updateOne({username: \"admin\"}, {\$set: {enabled: true, super_admin: true}})"'
```

Then give that account a password with the command above, if it has none.

## Go back to 2.4

2.4 can't read the upgraded database: its list of updates fails on the upgrade's own entry, and its list of alerts on one about a failed job.
So going back means restoring the backup from before the upgrade. It is in the backup folder, in
`before-3.0.0`, and is never deleted by Tegu. If you upgraded more than once, there are also `before-3.0.0-2` and so on: the upgrade's entry in
**Updates** names the right one, the one with the highest number.

What was recorded since the upgrade stays in the 3.0.0 database and doesn't come back with you. You need the folder `komodo-2.4` you
[saved](#save-these).

1. Stop Core:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env stop core
   ```

2. Restore the backup **with the 3.0.0 image**, into a new database. Use the folder's name from above, and
   another database name than the one here if you went back once before. This also takes over the servers' current keys, which have changed since.
   Check that the `image:` line of `core` isn't the 2.4 one, from an earlier try: 2.4 doesn't know this command, and starts as a server instead:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env \
     run --rm core core restore --into komodo_2_4 --folder before-3.0.0
   ```

   If it stops part way, or says that the database isn't empty, run it again with another name, and use that name in step 4.
   If it says that the restore finished with errors, the database is usable apart from what it lists, and running it again gives the same result.

3. Copy out the present keys. The 3.0.0 database needs them if you ever return to it:

   ```sh
   mkdir -m 700 tegu-keys-3.0.0 && docker cp komodo-core-1:/config/keys/. tegu-keys-3.0.0
   ```

   If the folder exists, it stops. Leave this command out only if you are starting this list again **and** the folder has `encryption.key` in it.
   Otherwise use another name.

   Only then, if you changed the encryption key since the upgrade, put the old one back:

   ```sh
   docker cp komodo-2.4/keys/encryption.key komodo-core-1:/config/keys/
   ```

4. Put the settings back, from the files in `komodo-2.4`: `core.env`, and `config.toml` and `komodo.cli.toml` if you have them.

   - If you [renamed the settings](#rename-the-settings), put back the whole `core.env` and the Compose file.
   - Otherwise put back what you removed since the upgrade. **One of them is `local_auth`: without it, 2.4 refuses the login with a password.**
   - Then **delete every line in `core.env` that starts with `TEGU_`**. 2.4 ignores them, but at your next upgrade they would count more than the
     `KOMODO_...` ones. If they name another database, Core refuses to start then.

   Then, in `core.env`, point Core at the database from step 2. 2.4 only knows this name of the setting:

   ```sh
   KOMODO_DATABASE_DB_NAME=komodo_2_4
   ```

   If a `config.toml` or `komodo.cli.toml` names the database (`db_name`), write the new name there too. The old name is the upgraded database,
   which 2.4 must not use.

5. Load the old images, and put the `image:` lines you had back into the Compose file, for `core` and `periphery`. Take out `pull_policy: never`:

   ```sh
   docker load -i komodo-2.4/images.tar
   cat komodo-2.4/image-names
   ```

   The lines you had are in the Compose file in `komodo-2.4`. The images are loaded under the names in `image-names`, which end in `:2` with the
   Compose file of 2.4. With another version behind the name, such as `:2.4.0`, Docker downloads the image instead.

6. Put the 2.4 agent back on every server where you upgraded it. Core 2.4 shows a server with a 3.0.0 agent as not OK.

   If you removed settings from the agent's `periphery.config.toml`, put them back first. They are in `periphery-2.4`. Then, as root:

   ```sh
   systemctl stop periphery
   cp periphery-2.4/periphery /usr/local/bin/periphery
   systemctl start periphery
   ```

   With `--user`, as the user who installed it:

   ```sh
   systemctl --user stop periphery
   cp periphery-2.4/periphery ~/.local/bin/periphery
   systemctl --user start periphery
   ```

   Without a saved copy, there may be one beside the program, as `periphery.previous`. It can also be a later one, if you updated the agent more than once:
   `periphery.previous --version` tells. Otherwise it is in the 2.4 agent image, at `/usr/local/bin/periphery`.

   In a container, `docker load -i periphery-2.4/image.tar`, put its `image:` line back, and run your `docker compose ... up -d`.

7. Start 2.4, with its agent on this machine:

   ```sh
   docker compose -p komodo -f komodo/mongo.compose.yaml \
     --env-file komodo/core.env --env-file komodo/periphery.env up -d
   ```

   The servers connect by themselves.

Old onboarding keys work again after this. Switch off the ones you don't need.

To upgrade again later, use the same steps. Core then makes another backup.
