---
title: Connect servers
description: Install the agent on a server, with systemd or in a container.
---

Each server runs an agent. Install it as a systemd service where you can: in a container, it only sees the disks you
mount into it.

## 1. Make a key

In **Settings > Servers**, click **Add server**. Give the server's name, and Core's address as that server reaches it.
**Create key** shows a key that works once, for 24 hours. It isn't shown again.

## 2. Install the agent

### With systemd

The server needs Python 3, and glibc 2.34 or later: Debian 12, Ubuntu 22.04, RHEL 9 or anything newer.
`ldd --version` shows the version.

Copy these files from the [build folder](install.md#1-build), and check them:

```sh
cd release/3.0.0
scp periphery setup-periphery.py periphery.config.toml SHA256SUMS my-server:
ssh my-server sha256sum -c --ignore-missing SHA256SUMS
```

On the server, as root and in the folder with the files, run this with your Core's address and the name you gave:

```sh
read -rsp "Onboarding key: " PERIPHERY_ONBOARDING_KEY && export PERIPHERY_ONBOARDING_KEY
python3 setup-periphery.py --binary periphery \
  --core-address http://core-host:9120 --connect-as my-server
unset PERIPHERY_ONBOARDING_KEY
systemctl enable periphery
```

This installs:

- the program, `/usr/local/bin/periphery`
- the service, `/etc/systemd/system/periphery.service`
- the settings, `/etc/komodo/periphery.config.toml`

If the agent doesn't stay running, the script says so and shows the end of its log.

To run it without root, see `scripts/readme.md` in the repository.

### In a container

Copy `komodo-agent.tar`, `compose/periphery.compose.yaml` and `compose/periphery.env` to the server. In `periphery.env`, set:

```sh
PERIPHERY_CORE_ADDRESS=http://core-host:9120
PERIPHERY_CONNECT_AS=my-server
PERIPHERY_ONBOARDING_KEY=the-key
```

Then start it:

```sh
docker load -i komodo-agent.tar
docker compose -p periphery -f periphery.compose.yaml --env-file periphery.env up -d
```

`PERIPHERY_INCLUDE_DISK_MOUNTS=/etc/hostname` in that file reports one disk, the one Docker keeps its data on. To see
another disk, mount it into the container and add its path there:

```yaml
    volumes:
      - /data:/data:ro
```

```sh
PERIPHERY_INCLUDE_DISK_MOUNTS=/etc/hostname,/data
```

The column **Docker disk** on the Cleanup page stays empty for such a server.

## 3. Take the key out

The server is listed as soon as its agent has connected. Then remove `onboarding_key` from
`periphery.config.toml`, or `PERIPHERY_ONBOARDING_KEY` from `periphery.env`. The agent has a key of its own by now.

If the server doesn't appear, look at the agent's log: `journalctl -u periphery`, or `docker logs periphery-periphery-1`
(`komodo-periphery-1` for the one beside Core).

## NVIDIA GPUs

GPUs show up by themselves with systemd, on every server where `nvidia-smi` works. Other makes aren't supported.

In a container, the server needs the NVIDIA Container Toolkit. Uncomment the `deploy:` block in `periphery.compose.yaml`.
Where SELinux is on (RHEL, Fedora), the container may not use the GPUs without this as well:

```yaml
    security_opt:
      - label=disable
```

With plain `docker run`, these are `--gpus all` and `--security-opt label=disable`.

No GPUs on the page? The agent's log says why, in a line with `GPU stats unavailable`.

## Update an agent

Copy the new files and run the installer again. It keeps the settings, keys and service file.
Run it as root. If it was installed with `--user`, run it with `--user` too, logged in as that user itself, for example with ssh:
switching to the user with `su` or `sudo` isn't enough.

```sh
python3 setup-periphery.py --binary periphery
```

A program that can't run on this server isn't installed. The one it replaces is kept as `periphery.previous`. If there is one
already, it is only replaced by a program that is running, for five minutes or more, and was never started again after a failure:
a broken one never takes the place of one that worked. If the new program doesn't stay running, the script shows its log and the
command to go back:

```sh
mv /usr/local/bin/periphery.previous /usr/local/bin/periphery && systemctl restart periphery
```

With `--user`, the program is in `~/.local/bin`, and the command is `systemctl --user`.

For a container, load the new image, change the version in the `image:` line, and run the same `docker compose ... up -d`.

## Remove a server

Stop its agent, with `systemctl disable --now periphery` or `docker compose -p periphery down`. Then delete the server with
the button on its page.

## When Core refuses the key

A server shows **Invalid Pubkey** when its agent uses another key than before, for example after you installed the
server anew. If you know why, click it and confirm the new key. If you don't, find out first: something else may be using that name.

## When the agent refuses Core

An agent accepts only the Core it connected to first. After you moved to a Core with new keys, make it forget the old one, as root:

```sh
systemctl stop periphery
rm /etc/komodo/keys/core.pub /etc/komodo/keys/core.pq
systemctl start periphery
```

In a container:

```sh
docker exec periphery-periphery-1 rm /config/keys/core.pub /etc/komodo/keys/core.pq
docker restart periphery-periphery-1
```

The agent beside Core is called `komodo-periphery-1` instead.

It then accepts the next Core at the address it is set to.

## When the server can't reach Core

Core can connect to the agent instead. Leave out `--core-address` and the onboarding key: the agent then listens on port 8120.

The agent accepts the first Core that connects. Give it Core's key when you install it, so nobody else can be first.
The key is in **Settings > Servers**, below the table:

```sh
python3 setup-periphery.py --binary periphery --core-public-keys=THE-KEY
```

Then the server has to be entered in Core. The page has no form for that, so put the first one in `core.env` before Core's first
start, with `KOMODO_FIRST_SERVER_NAME` and `KOMODO_FIRST_SERVER_ADDRESS=https://my-server:8120`. A server already listed can be
switched over in its **Config** tab, under **Address**.
