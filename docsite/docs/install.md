---
title: Install
description: Build the images and the agent, and start Core.
---

Nothing is published to download. You build everything once, on any machine with this repository,
and copy the files to where they run.

## 1. Build

The machine needs podman, or docker with buildx. The compilers run in containers.

```sh
scripts/build-release.sh
```

This takes a few minutes and writes the folder `release/3.0.0`:

| File | What it is |
|---|---|
| `komodo-core.tar` | the image of Core |
| `komodo-agent.tar` | the image of the agent |
| `periphery` | the agent as a program, for systemd |
| `setup-periphery.py`, `periphery.config.toml` | install that program |
| `SHA256SUMS` | checksums, to check the copies |

For arm64 servers, run `scripts/build-release.sh --arch arm64`, which writes `release/3.0.0-arm64`. On an amd64 machine
that needs QEMU: the package `qemu-user-static`, and on Debian and Ubuntu also `binfmt-support`. The arm64 files were
only tried under emulation, not on a real arm64 server. The images in them have names of their own, such as
`komodo-agent:3.0.0-arm64`: write that in the `image:` lines of an arm64 server.

## 2. Copy to the machine for Core

**Is Komodo on that machine already? Stop here**: these commands would overwrite its settings. Go to [Update](#update) or
[Upgrade from 2.4](upgrade-from-2.4.md).

It needs Docker with Compose 2.24 or later. Copy the two images and the `compose` folder there, as `komodo`:

```sh
ssh core-host mkdir -m 700 komodo &&
scp release/3.0.0/komodo-*.tar release/3.0.0/SHA256SUMS compose/* core-host:komodo/
```

If it says that the folder exists, nothing was copied: look at what is in it first. If only the copying failed, before you edited
anything there, run the `scp` line alone.

Then, on that machine. The `.env` files will hold passwords and keys, so only you may read them:

```sh
chmod 600 komodo/*.env
(cd komodo && grep tar SHA256SUMS | sha256sum -c)
docker load -i komodo/komodo-core.tar
docker load -i komodo/komodo-agent.tar
```

## 3. Set it up

Edit `komodo/core.env` **before the first start**:

| Setting | Set it to |
|---|---|
| `KOMODO_HOST` | the address you open in the browser, with `http://` or `https://`. With `https://` here and plain `http` in the browser, logging in with a second factor fails |
| `KOMODO_DATABASE_USERNAME`, `KOMODO_DATABASE_PASSWORD` | your own. The database is created with them, and changing them here later doesn't change them there |
| `KOMODO_INIT_ADMIN_USERNAME`, `KOMODO_INIT_ADMIN_PASSWORD` | your login, instead of `admin` and `changeme`. The password needs at least 8 characters. Write a `$` in it as `$$` here, and log in with one `$` |
| `KOMODO_JWT_SECRET` | the output of `openssl rand -hex 32`. Without it, everybody is logged out when Core restarts |
| `TZ` | your time zone, for example `Europe/Berlin`. The daily jobs follow it |
| `COMPOSE_KOMODO_BACKUPS_PATH` | the folder for the database backups, `/etc/komodo/backups` unless you change it |
| `KOMODO_TRUSTED_PROXIES` | `none`, if there is no reverse proxy in front of Core |

**Don't leave the username empty.** Core makes this account at its first start, and nobody else can sign up. Without a username, whoever opens the
page first becomes the admin.

`komodo/periphery.env` is for the agent on this same machine. It works as it is. To leave that agent out,
remove the `periphery` service from `mongo.compose.yaml`.

## 4. Start

```sh
docker compose -p komodo -f komodo/mongo.compose.yaml \
  --env-file komodo/core.env --env-file komodo/periphery.env up -d
```

Open `http://core-host:9120` and log in. The machine itself is listed as the server `Local`. If the page doesn't open,
the log says why:

```sh
docker logs komodo-core-1
```

If the log says `Nobody can log in`, Core couldn't make your account, for example because the password is too short. Correct it in `core.env`
and run the `docker compose ... up -d` command again. Once the account exists, these two settings do nothing: change the password on the page, or
[on Core's machine](jobs-and-keys.md#when-you-cant-log-in) if you can't log in.

Next: [connect the other servers](connect-servers.md), and
[keep a copy of the keys](backup-and-restore.md#keep-the-keys) somewhere else.

## Use HTTPS

Put a reverse proxy in front of port 9120. It must pass websockets, and the `Host` header as it came. For nginx:

```nginx
location / {
  proxy_pass http://127.0.0.1:9120;
  proxy_http_version 1.1;
  proxy_set_header Host $host;
  proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
  proxy_set_header Upgrade $http_upgrade;
  proxy_set_header Connection "upgrade";
}
```

Set `KOMODO_HOST` to the `https://` address, and leave `KOMODO_TRUSTED_PROXIES` out: Core trusts proxies on
the same machine or a private network.

Or let Core do it: put `key.pem` and `cert.pem` in a folder, mount it to `/config/ssl` in the `core` service, and set
`KOMODO_SSL_ENABLED=true`. A renewed certificate is used within a minute.

## Update

To go from one 3.x build to the next, keep your Compose file and settings, and only change the images:

1. In **Settings > Jobs**, run **Back up the database**. Going back to the older build means [restoring it](backup-and-restore.md#restore-a-backup).
2. Keep the image you have, before you load the new one. A new build of the same version takes over its name:

   ```sh
   old=komodo-core-$(date +%F)
   mkdir $old && docker save -o $old/image.tar $(docker inspect -f '{{.Config.Image}}' komodo-core-1)
   ```

   If it says that the folder exists, there is an image from an earlier update today: put another name after `old=`. If saving
   failed, delete the folder and run this again.

3. [Build](#1-build), copy `komodo-core.tar` to Core's machine, and `docker load -i` it there.
4. Change the version in the `image:` line of `core`, if it is another one, and run the `docker compose ... up -d` command from [Start](#4-start).
5. [Update the agents](connect-servers.md#update-an-agent), one by one.
