---
title: Connect servers
description: Install the agent on a server, with systemd or in a container.
---

Each server runs an agent. Install it as a systemd service where you can: in a container, it only sees the disks you
mount into it.

## 1. Make a key

In **Settings > Servers**, click **Add server**. Give the server's name, and Core's address as that server reaches it.
**Create key** shows a key that works once, for 24 hours. It isn't shown again. Below it are the commands and settings from the next
step, with your name and address filled in.

## 2. Install the agent

### With systemd

The server needs Python 3, and glibc 2.34 or later: Debian 12, Ubuntu 22.04, RHEL 9 or anything newer.
`ldd --version` shows the version.

Copy these files from the [build folder](install.md#1-build), and check them:

```sh
cd release/3.0.0
scp periphery setup-periphery.py periphery.config.toml SHA256SUMS my-server:
ssh my-server 'grep -v tar SHA256SUMS | sha256sum -c'
```

On the server, as root and in the folder with the files, run this with your Core's address and the name you gave. It asks for the key, so
that the key isn't in the shell's history or the list of processes:

```sh
read -rsp "Onboarding key: " PERIPHERY_ONBOARDING_KEY &&
export PERIPHERY_ONBOARDING_KEY &&
python3 setup-periphery.py --binary periphery \
  --core-address http://core-host:9120 --connect-as my-server &&
systemctl enable periphery; unset PERIPHERY_ONBOARDING_KEY
```

This installs:

- the program, `/usr/local/bin/periphery`
- the service, `/etc/systemd/system/periphery.service`
- the settings, `/etc/tegu/periphery.config.toml`, or in `/etc/komodo` if that folder is there from Komodo 2.4. The script says which

If the agent doesn't stay running, the script says so and shows the end of its log.

To run it without root, see `scripts/readme.md` in the repository.

### In a container

Copy the image and the two files from `compose` to the server, into a new folder that only you can open:

```sh
ssh my-server mkdir -m 700 tegu-agent &&
scp release/3.0.0/tegu-agent.tar release/3.0.0/SHA256SUMS \
  compose/periphery.compose.yaml compose/periphery.env my-server:tegu-agent/
```

On the server, in that folder:

```sh
chmod 600 periphery.env
grep agent SHA256SUMS | sha256sum -c
```

In `periphery.env`, put these in place of the lines with the same names:

```sh
PERIPHERY_CORE_ADDRESS=http://core-host:9120
PERIPHERY_CONNECT_AS=my-server
PERIPHERY_ONBOARDING_KEY=the-key
```

Then start it:

```sh
docker load -i tegu-agent.tar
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

### An agent that is installed already

The installer doesn't change the settings of an agent that is there already, so it doesn't write the key either. To connect such an agent,
change these lines in `/etc/tegu/periphery.config.toml` yourself, or in `/etc/komodo/periphery.config.toml` if that one is there from Komodo 2.4:

```toml
core_address = "http://core-host:9120"
connect_as = "my-server"
onboarding_key = "the-key"
```

Put them **in place of** the lines with the same names, also of one called `core_addresses`. With a setting in it twice, the agent doesn't start.
Then run `systemctl restart periphery`. If the agent was connected to another Core before, it
[refuses this one](#when-the-agent-refuses-core) until you make it forget the other.

With `--user`, the file is `~/.config/tegu/periphery.config.toml`, or in `~/.config/komodo`, and the command is `systemctl --user`.

## 3. Take the key out

The server is listed as soon as its agent has connected. Then remove `onboarding_key` from
`periphery.config.toml`, or `PERIPHERY_ONBOARDING_KEY` from `periphery.env`. The agent has a key of its own by now.

If the server doesn't appear, look at the agent's log: `journalctl -u periphery`, or `docker logs periphery-periphery-1`
(`tegu-periphery-1` for the one beside Core, or `komodo-periphery-1` if `docker ps -a` shows that).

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

A program that can't run on this server isn't installed. The one it replaces is kept as `periphery.previous`.

If there is a `periphery.previous` already, the script first checks the program installed now. That one only takes its place if it has been
running for five minutes or more, and systemd didn't have to start it again after a failure since it was last started by hand or at boot.
The script checks nothing else: a program that runs but does something wrong is kept too.

If the new program doesn't stay running, the script shows its log and the command to go back:

```sh
mv /usr/local/bin/periphery.previous /usr/local/bin/periphery && systemctl restart periphery
```

With `--user`, the program is in `~/.local/bin`, and the command is `systemctl --user`.

### The service file

A service file made by an older version of the script has no `RestartSec=5`, and an update doesn't add it. Without that line, systemd gives up
after a few quick failures, for example while the port is taken, and the agent stays off until you start it. To get it, run the script
once with `--force-service-file`, and with `--user` too if it was installed that way:

```sh
python3 setup-periphery.py --binary periphery --force-service-file
```

This writes the whole service file anew. **Changes you made in it are lost**, such as `User=`. If you made any, add `RestartSec=5` below
`Restart=on-failure` yourself instead, then run `systemctl daemon-reload`
(`systemctl --user daemon-reload` with `--user`).

### An agent in a container

Load the new image, change the version in the `image:` line, and run the same `docker compose ... up -d`.

## Remove a server

Stop its agent, with `systemctl disable --now periphery` or `docker compose -p periphery down`. Then delete the server with
the button on its page.

## When Core refuses the key

A server shows **Invalid Pubkey** when its agent uses another key than before, for example after you installed the
server anew. If you know why, click it and confirm the new key. If you don't, find out first: something else may be using that name.

## When the agent refuses Core

An agent accepts only the Core it connected to first. After you moved to a Core with new keys, make it forget the old one.

**If the agent uses `/etc/komodo`, from Komodo 2.4**, write that for `/etc/tegu` in all these commands. Its log names its folder, after
`Folder of the agent`. With the wrong one, the agent keeps refusing.

As root:

```sh
systemctl stop periphery
rm /etc/tegu/keys/core.pub /etc/tegu/keys/core.pq
systemctl start periphery
```

In a container:

```sh
docker exec periphery-periphery-1 rm /config/keys/core.pub /etc/tegu/keys/core.pq
docker restart periphery-periphery-1
```

The agent beside Core is called `tegu-periphery-1` instead, or `komodo-periphery-1` if `docker ps -a` shows that.

It then accepts the next Core at the address it is set to. If you gave it Core's key in `core_public_keys`, that setting still counts: change it too.

**If Core connects to the agent**, and not the agent to Core, don't delete `core.pub`. The agent would accept whoever connects first, and one in a
container doesn't start without that file, as `PERIPHERY_CORE_PUBLIC_KEYS` names it. Write Core's new key into it instead, the one shown in
**Settings > Servers**. As root:

```sh
echo 'THE-KEY' >/etc/tegu/keys/core.pub
rm -f /etc/tegu/keys/core.pq
systemctl restart periphery
```

In a container:

```sh
docker exec periphery-periphery-1 sh -c 'echo "THE-KEY" >/config/keys/core.pub; rm -f /etc/tegu/keys/core.pq'
docker restart periphery-periphery-1
```

With `--user`, the keys are in `~/tegu/keys`, or in `~/komodo/keys` from Komodo 2.4, and the command is `systemctl --user`, without root.

## Post-quantum keys

Core and every agent have a key each, to prove who they are. Beside it, each has a second one that a quantum computer couldn't forge either.
You don't have to set anything up:

- **They are made by themselves.** At startup, Core and the agent add the second key to their key file if it has none. The first key stays the same.
- **They are required once seen.** Each side remembers the other's second key from the first login that proves it. After that, it accepts no login
  without it.
- **They are rotated together.** The **Rotate** buttons renew both keys, the one for a server in its **Config** tab, the one for Core in
  **Settings > Servers**. The [daily job](jobs-and-keys.md) does it for the agents' keys only, never for Core's. An agent that is offline
  while Core's key is rotated refuses Core afterwards, see [Core's own key](jobs-and-keys.md#cores-own-key).

A key written into the settings itself, instead of `file:` and a path, isn't rotated and gets no second key. The same goes for a key file that can't be written.

Core's key in **Settings > Servers** has two parts with a dot between them, `KEY.FINGERPRINT`. The part after the dot stands for the second key. Give an agent both
parts, with `--core-public-keys=KEY.FINGERPRINT`, and it requires both from the first login on.

After you put back an old key file, the other side may refuse the login, as it expects the newer keys:

- Core shows the server as **Invalid Pubkey**, see [above](#when-core-refuses-the-key).
- An agent [refuses Core](#when-the-agent-refuses-core). It keeps Core's first key in `core.pub`, and what it knows of the second one in `core.pq`.

## When the server can't reach Core

Core can connect to the agent instead. Leave out `--core-address` and the onboarding key: the agent then listens on port 8120.

The agent accepts the first Core that connects. Give it Core's key when you install it, so nobody else can be first.
The key is in **Settings > Servers**, below the table:

```sh
python3 setup-periphery.py --binary periphery --core-public-keys=THE-KEY
```

Then the server has to be entered in Core. The page has no form for that, so put the first one in `core.env` before Core's first
start, with `TEGU_FIRST_SERVER_NAME` and `TEGU_FIRST_SERVER_ADDRESS=https://my-server:8120`. A server already listed can be
switched over in its **Config** tab, under **Address**.
