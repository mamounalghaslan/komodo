# The agent setup script

```
usage: setup-periphery [-h] --binary BINARY [--user] [--root-directory ROOT_DIRECTORY] [--core-address CORE_ADDRESS]
                       [--connect-as CONNECT_AS] [--onboarding-key ONBOARDING_KEY]
                       [--onboarding-key-file ONBOARDING_KEY_FILE] [--force-service-file]
                       [--core-public-keys CORE_PUBLIC_KEYS]

Install the Tegu agent, managed by systemd

options:
  -h, --help            show this help message and exit
  --binary, -b BINARY   The agent's program to install: the 'periphery' file 'scripts/build-release.sh' built.
  --user, -u            Install systemd '--user' service (default: False)
  --root-directory, -r ROOT_DIRECTORY
                        Specify the agent's root directory. (default: /etc/tegu, or ~/tegu with --user. Where only the
                        folder of Komodo 2.4 exists, or only that one holds the agent's own key, that one:
                        /etc/komodo, or ~/komodo) (default: None)
  --core-address, -c CORE_ADDRESS
                        Specify the Tegu Core address for outbound connection. Leave blank to enable inbound connection
                        server. (default: None)
  --connect-as, -n CONNECT_AS
                        Specify the Server name to connect as. Defaults to hostname. (default: hostname)
  --onboarding-key, -k ONBOARDING_KEY
                        Give an onboarding key for automatic Server onboarding into Tegu Core. It stays in the shell
                        history and shows in 'ps' while the installer runs: prefer '--onboarding-key-file' or the
                        PERIPHERY_ONBOARDING_KEY environment variable. (default: None)
  --onboarding-key-file ONBOARDING_KEY_FILE
                        Read the onboarding key from this file (surrounding whitespace is ignored). (default: None)
  --force-service-file  Recreate the systemd service file even if it already exists. (default: False)
  --core-public-keys CORE_PUBLIC_KEYS
                        Comma separated list of the Core public keys the agent accepts: base64 SPKI keys (Core's is in
                        Tegu, under Settings > Servers), or 'file:/path/to/core.pub' (PEM). A key is written to <root
                        directory>/keys/core.pub (a second one to keys/core-2.pub, ...), a file the agent updates when
                        Core rotates its key; a file which holds another key stops the installer. A key given as
                        '<key>.<fingerprint>' (as Core 2.4 and later shows it) also pins Core's post-quantum key, in
                        keys/core.pq: Core has to prove both from its first login. Given again on a re-run, it replaces
                        the Core public keys of the existing config. Without them, the agent trusts the first Core which
                        connects, and pins its key there. (default: )
```

`setup-periphery.py` sets up the Tegu agent on a host, managed by systemd. It downloads nothing: it installs the
`periphery` program that `scripts/build-release.sh` built, given with `--binary`.

Build once, then copy the program with the two files the installer needs beside it to each server,
and the checksums to check them there:

```sh
scripts/build-release.sh   # --arch arm64 for arm64 servers, its images are tagged <version>-arm64
cd release/<version>       # release/<version>-arm64
scp periphery setup-periphery.py periphery.config.toml SHA256SUMS my-server:
ssh my-server 'grep -v tar SHA256SUMS | sha256sum -c'
```

The server needs Python 3, and glibc 2.34 or later (`ldd --version` shows it): Debian 12, Ubuntu 22.04, RHEL 9 or later.

*Note*. This script can be **run multiple times without issue**, and it won't change existing config after the first run.
To update the agent, copy the new files over and run it again.
The new program is copied next to the installed one, and only replaces it once it is complete and runs (`periphery --version`):
one which doesn't run on the host, eg. built for another architecture, leaves the installed agent running.
The agent is restarted at the end, and watched for a few seconds. If it doesn't stay running (a config it rejects, a port already
taken), the installer prints the end of its log and exits with an error.

*Note*. The program an update replaces is kept beside the new one, as `periphery.previous`. If there is one already, it is only
replaced when the installed program has been running for five minutes or more, and systemd didn't have to start it again after a
failure since it was last started by hand or at boot. Nothing else is checked. To go back to it:
`mv /usr/local/bin/periphery.previous /usr/local/bin/periphery && systemctl restart periphery`
(with `--user`: in `~/.local/bin`, and `systemctl --user`).

*Note*. The config file is written readable by its owner only, as it can hold the onboarding key and other secrets.
Re-running the script also restricts a config file written by an earlier version of the script (unless the agent runs as another
user than the owner of the file, and couldn't read it anymore).
Remove `onboarding_key` from the config file once the Server shows up in Tegu.

*Note*. The onboarding key is taken from the `PERIPHERY_ONBOARDING_KEY` environment variable, from a file with
`--onboarding-key-file <path>`, or from `--onboarding-key <key>`: give it one way only (more than one is an error).
Prefer the variable or the file. A key given as `--onboarding-key` stays in the shell history, and any local user can read it
in `ps` while the installer runs. `read -rs` (bash) sets the variable without showing the key or putting it into the history,
as in the examples below.
Like the other settings, the key is only written into a new config file. With one there already, put the lines into it by hand, in place of
those with the same names: `core_address`, `connect_as` and `onboarding_key`.

*Note*. Without `--core-address`, the agent accepts inbound connections from Core on port 8120.
Without `--core-public-keys`, it trusts the first Core which connects, and pins that Core's public key at `<root directory>/keys/core.pub`.
Until Core has connected, let only Core reach the port, or pass Core's public key with `--core-public-keys` (it is in Tegu, under Settings > Servers).

*Note*. `--core-public-keys=<key>` writes the key to `<root directory>/keys/core.pub` (PEM, readable by its owner only), the file
the agent reads Core's key from by default, and leaves `core_public_keys` out of the config. A Core key rotation (`RotateCoreKeys`)
updates that file where it is, which it can't do for a key written into `core_public_keys` itself. Several keys go to
`keys/core.pub`, `keys/core-2.pub`, ..., named in `core_public_keys` (each rotation updates the file of the Core rotating);
`file:` entries are kept as given. A file which already holds another key is never written over: the installer stops and says so
(eg. Core rotated its key since: leave `--core-public-keys` out to keep it).
Core shows its key as `<key>.<fingerprint>`, with the fingerprint of its post-quantum key. Given in this form, the
key goes to the file as before, and `<key>.<fingerprint>` to `<root directory>/keys/core.pq`, where the agent keeps the
post-quantum keys it requires: Core then has to prove both from its first login. Without the fingerprint, the agent pins the
post-quantum key Core proves first. A `core.pq` (or a file of the key) which holds another fingerprint for the key stops the installer
too. So does a line of `core.pq` which starts with a key but has no fingerprint after it which the agent can read: the agent accepts no
Core with that key until the line is corrected or removed.
Given on a re-run, the flag also replaces `core_public_keys` of the existing config: a key an earlier installer wrote into it
is commented out, and the file pin used instead (the installer prints what it changed).

There's two ways to install the agent: `System` and `User`

## System (requires root)

Note. Run this as root (eg. after `sudo -i`), in the folder with the copied files.

```sh
read -rsp "Onboarding key: " PERIPHERY_ONBOARDING_KEY &&
export PERIPHERY_ONBOARDING_KEY &&
python3 setup-periphery.py --binary periphery \
  --core-address http://core-host:9120 --connect-as my-server &&
systemctl enable periphery; unset PERIPHERY_ONBOARDING_KEY
```

Will install to paths:
- periphery (binary) -> `/usr/local/bin/periphery`
- periphery.service -> `/etc/systemd/system/periphery.service`
- periphery.config.toml -> `/etc/tegu/periphery.config.toml`
- its keys -> `/etc/tegu/keys`, made by the agent itself

If `/etc/komodo` is there from Komodo 2.4, both go there instead, unless `/etc/tegu` is in use already.

## User

*Note*. The user running the agent must be a member of the docker group, in order to reach Docker.

*Note*. Log in as this user itself, eg. with ssh: `su` and `sudo` don't start its systemd, and the installer then stops before it
installs anything.

```sh
read -rsp "Onboarding key: " PERIPHERY_ONBOARDING_KEY &&
export PERIPHERY_ONBOARDING_KEY &&
python3 setup-periphery.py --binary periphery --user \
  --core-address http://core-host:9120 --connect-as my-server &&
systemctl --user enable periphery; unset PERIPHERY_ONBOARDING_KEY
```

Will install to paths:
- periphery (binary) -> `$HOME/.local/bin`
- periphery.service -> `$HOME/.config/systemd/user/periphery.service`
- periphery.config.toml -> `$HOME/.config/tegu/periphery.config.toml`
- its keys -> `$HOME/tegu/keys`, made by the agent itself

If `$HOME/.config/komodo` and `$HOME/komodo` are there from Komodo 2.4, they go there instead, by the same rule.

*Note*. Ensure the user running the agent has write permissions to the configured `root_directory`.

*Note*. To ensure the agent stays running when your user logs out, use this:
```shell
sudo loginctl enable-linger $USER
```

For additional information on configuring the systemd service, see the systemd service file documentation here:
[https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html](https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html).

## Force Service File Recreation

Usually the installer will only create the systemd service files (`periphery.service`) if one doesn't already exist.
This means the user is free to customize it to fit their needs, such as changing the `User=` running the binary.
The config and the Core public key files the installer creates then belong to that user.

You can change this behavior by passing `--force-service-file`, which will restore the service file
to the current default. Your changes in it are lost.

A service file made by an earlier version of the script has no `RestartSec=5`, and only gets it this way (or by hand, followed by
`systemctl daemon-reload`). Without it, systemd gives up after a few quick failures, eg. while the port is taken.

Example:

```sh
python3 setup-periphery.py --binary periphery --force-service-file
```
