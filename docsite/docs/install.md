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
only tried under emulation, not on a real arm64 server.

## 2. Copy to the machine for Core

It needs Docker with Compose 2.24 or later. Copy the two images and the `compose` folder there, as `komodo`:

```sh
ssh core-host mkdir -p komodo
scp release/3.0.0/komodo-*.tar release/3.0.0/SHA256SUMS compose/* core-host:komodo/
```

Then, on that machine:

```sh
(cd komodo && sha256sum -c --ignore-missing SHA256SUMS)
docker load -i komodo/komodo-core.tar
docker load -i komodo/komodo-agent.tar
```

## 3. Set it up

Edit `komodo/core.env` **before the first start**:

| Setting | Set it to |
|---|---|
| `KOMODO_HOST` | the address you open in the browser, with `http://` or `https://`. With `https://` here and plain `http` in the browser, logging in with a second factor fails |
| `KOMODO_DATABASE_USERNAME`, `KOMODO_DATABASE_PASSWORD` | your own. The database is created with them, and changing them here later doesn't change them there |
| `KOMODO_INIT_ADMIN_USERNAME`, `KOMODO_INIT_ADMIN_PASSWORD` | your login |
| `KOMODO_JWT_SECRET` | the output of `openssl rand -hex 32`. Without it, everybody is logged out when Core restarts |
| `TZ` | your time zone, for example `Europe/Berlin`. The daily jobs follow it |
| `COMPOSE_KOMODO_BACKUPS_PATH` | the folder for the database backups, `/etc/komodo/backups` unless you change it |
| `KOMODO_TRUSTED_PROXIES` | `none`, if there is no reverse proxy in front of Core |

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
