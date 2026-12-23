---
title: Configuration
description: Where the settings of Core and the agent are, and the ones you may want to change.
---

Every setting, with its default, is described in two files in the repository: `config/core.config.toml` for Core and
`config/periphery.config.toml` for the agent. This page has the ones you are most likely to need.

## Where to set them

A setting can be in a file or in an environment variable. The variable has the same name in capitals, with a prefix: `backups_folder` is
`KOMODO_BACKUPS_FOLDER` for Core, and `port` is `PERIPHERY_PORT` for the agent. **The variable wins.** Restart the program after a change.

| | Variables | File |
|---|---|---|
| Core | `komodo/core.env` | mount your own to `/config/config.toml` in the container |
| Agent, container | `periphery.env` | mount your own to `/config/config.toml` in the container |
| Agent, systemd | | `/etc/komodo/periphery.config.toml` |

- After changing an `.env` file, run the `docker compose ... up -d` command again. `restart` doesn't read it.
- In an `.env` file, write `$` as `$$`.
- An empty variable counts as not set. A list is separated by commas.
- To keep a secret out of the variables, put it in a file and add `_FILE` to the name: `KOMODO_JWT_SECRET_FILE=/run/secrets/jwt`.
- A value that can't be read stops the program, and its log names the setting.
- A name Core or the agent doesn't know in a **file** is logged as a warning, and otherwise ignored.
- **Variables** of features removed since 2.4 are named in one warning at startup, without their values. A variable with a typing mistake is
  ignored without a word, so check the spelling.

## Core

### Address and login

| Setting | Default | What it does |
|---|---|---|
| `KOMODO_HOST` | | the address in the browser, with `http://` or `https://` |
| `KOMODO_PORT` | `9120` | the port |
| `KOMODO_SSL_ENABLED` | `false` | serve HTTPS, with the two files below |
| `KOMODO_SSL_KEY_FILE` | `/config/ssl/key.pem` | |
| `KOMODO_SSL_CERT_FILE` | `/config/ssl/cert.pem` | |
| `KOMODO_TRUSTED_PROXIES` | the same machine and private networks | who may tell Core a client's address. `none` without a reverse proxy |
| `KOMODO_JWT_SECRET` | a new one at each start | signs logins. At least 32 characters |
| `KOMODO_JWT_TTL` | `1-day` | how long a login lasts |
| `KOMODO_MIN_PASSWORD_LENGTH` | `8` | for new passwords |

### Database

| Setting | Default | What it does |
|---|---|---|
| `KOMODO_DATABASE_ADDRESS` | | host and port. The Compose file sets `mongo:27017` |
| `KOMODO_DATABASE_USERNAME`, `KOMODO_DATABASE_PASSWORD` | | |
| `KOMODO_DATABASE_DB_NAME` | `komodo` | the database's name. Change it after a [restore](backup-and-restore.md#restore-a-backup) |

### History

| Setting | Default | What it does |
|---|---|---|
| `KOMODO_MONITORING_INTERVAL` | `15-sec` | how often Core asks every server. Also `1-sec`, `5-sec`, `1-min`, `5-min`, `15-min` |
| `KOMODO_KEEP_STATS_FOR_DAYS` | `14` | statistics. `0` keeps them forever, in this and the next three |
| `KOMODO_KEEP_ALERTS_FOR_DAYS` | `14` | alerts, counted from when they closed |
| `KOMODO_KEEP_UPDATES_FOR_DAYS` | `0` | entries in Updates, however important |
| `KOMODO_KEEP_LOGIN_RECORDS_FOR_DAYS` | `90` | recent logins |
| `KOMODO_TIMEZONE` | `TZ`, else the container's | the time zone of the daily jobs |

Disk scans are kept forever.

### Backups and keys

| Setting | Default | What it does |
|---|---|---|
| `KOMODO_BACKUPS_FOLDER` | `/backups` | inside the container. `COMPOSE_KOMODO_BACKUPS_PATH` is the folder on the machine |
| `KOMODO_MAX_BACKUPS` | `14` | how many to keep. `0` keeps all |
| `KOMODO_PRIVATE_KEY_FILE` | `/config/keys/core.key` | Core's own key. Made at the first start |
| `KOMODO_ENCRYPTION_KEY_FILE` | `/config/keys/encryption.key` | encrypts the secrets in the database. Made at the first start |

## Agent

| Setting | Default | What it does |
|---|---|---|
| `core_address` | | Core's address. Without it, the agent waits for Core to connect |
| `connect_as` | | the server's name in Core |
| `onboarding_key` | | the key from **Add server**. Take it out once the server is listed |
| `core_public_keys` | the first Core's key | which Core to accept |
| `core_tls_insecure_skip_verify` | `false` | accept a self-signed certificate of Core |
| `root_directory` | `/etc/komodo` | where the agent keeps its keys |
| `stats_polling_rate` | `5-sec` | how often the agent reads the machine's numbers |
| `container_stats_polling_rate` | `30-sec` | the same, for each container |
| `include_disk_mounts` | every disk | only report these |
| `exclude_disk_mounts` | none | don't report these |
| `port` | `8120` | when Core connects to the agent |
| `allowed_ips` | everybody | who may connect on that port |

In `periphery.env` these are `PERIPHERY_CORE_ADDRESS`, `PERIPHERY_CONNECT_AS` and so on.
