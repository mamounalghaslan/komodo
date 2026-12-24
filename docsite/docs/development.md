---
title: Development
description: Build, run and test the code.
---

## What is where

| Folder | What it is |
|---|---|
| `bin/core` | Core: the API, the jobs, the alerts, the upgrade from Komodo 2.4 |
| `bin/periphery` | the agent |
| `client/core/rs` | the types Core, the agent and the page share |
| `client/core/ts` | the same types for the page, generated from the Rust ones |
| `client/periphery` | what Core can ask the agent |
| `lib` | shared libraries: database, encoding of the messages, formatting of logs, transport between Core and agent |
| `ui` | the page, with React and Mantine |
| `docsite` | these pages |
| `compose`, `config`, `scripts` | what gets installed |

## What you need

Rust (stable), Node 26 or later, a MongoDB, and `typeshare` (`cargo install typeshare-cli`).

To only build what you install, `scripts/build-release.sh` needs none of these, see [Install](install.md#1-build).

## Run it

1. Start a database:

   ```sh
   docker run -d --name dev-mongo -p 127.0.0.1:27017:27017 mongo
   ```

2. Make `.dev/core.config.toml`. Git ignores this folder:

   ```toml
   host = "http://localhost:9120"
   private_key = "file:.dev/keys/core.key"
   encryption_key = "file:.dev/keys/encryption.key"
   backups_folder = ".dev/backups"
   ui_path = "ui/dist"
   init_admin_username = "admin"
   init_admin_password = "dev-password"
   jwt_secret = "a-secret-of-at-least-32-characters"
   first_server_address = "http://localhost:8120"
   cors_allowed_origins = ["http://localhost:5173"]
   cors_allow_credentials = true
   database.address = "localhost:27017"
   ```

   And `.dev/periphery.config.toml`:

   ```toml
   ssl_enabled = false
   root_directory = ".dev/periphery"
   ```

3. Make the folders, and build the page:

   ```sh
   mkdir -p .dev/keys .dev/backups .dev/periphery
   (cd client/core/ts && npm ci && npm run build)
   (cd ui && npm ci && npm run build)
   ```

4. Start Core and the agent, each in its own terminal:

   ```sh
   TEGU_CONFIG_PATHS=.dev/core.config.toml cargo run -p tegu_core
   ```

   ```sh
   cargo run -p tegu_periphery -- -c .dev/periphery.config.toml
   ```

5. Open `http://localhost:9120`. To work on the page, put `VITE_TEGU_HOST=http://localhost:9120` in `ui/.env.development`,
   run `npm run dev` in `ui`, and open `http://localhost:5173`.

The agent uses the Docker of your machine. **The Cleanup page deletes for real there.** For work on cleanup, start a Docker to throw away, and give the
agent its address in `DOCKER_HOST`:

```sh
docker run -d --privileged --name dev-docker -e DOCKER_TLS_CERTDIR= -p 127.0.0.1:23750:2375 docker:dind
DOCKER_HOST=tcp://127.0.0.1:23750 cargo run -p tegu_periphery -- -c .dev/periphery.config.toml
```

## After changing a shared type

Generate the TypeScript types again and rebuild:

```sh
node client/core/ts/generate_types.mjs
(cd client/core/ts && npm run build)
```

## Test

```sh
cargo fmt --all -- --check
cargo test --workspace
(cd client/core/ts && npm test)
(cd ui && npm test && npm run build)
(cd ui && npm run lint:install && npm run lint)
sh scripts/check-old-name.sh
```

The last one refuses the old name, Komodo, in new places. The script lists where it may stay, and why.

Some Rust tests need a database or a Docker, and are left out unless you ask. Run those one at a time, by name.
**They write and delete there, so only give them ones to throw away**:

```sh
TEGU_TEST_MONGO_URI=mongodb://127.0.0.1:27017 \
TEGU_TEST_DOCKER_HOST=tcp://127.0.0.1:23750 \
cargo test --workspace name_of_the_test -- --ignored
```

## These pages

```sh
cd docsite
npm ci
npm start        # shows changes right away
npm run build    # fails on a broken link
```

## Data written by Komodo 2.4

Databases keep entries written by Komodo 2.4 forever. The names it used for operations, resources and alerts must stay readable. The test `every_2_4_name_still_loads` checks this,
with samples in the repository. A new field on something stored needs a default, or old entries stop loading.
