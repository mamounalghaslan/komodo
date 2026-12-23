# komodo_client

The client the UI calls Komodo Core with. It isn't published: the UI takes it from this folder.
Its types (`src/types.ts`) are generated from the Rust ones by `node client/core/ts/generate_types.mjs`.

```ts
import { KomodoClient, Types } from "komodo_client";

const url = "https://komodo.example.com";

// Log in with the username and password. An account with a second
// factor answers with the challenge for it instead of the token.
const login = await KomodoClient(url, {
  type: "jwt",
  params: { jwt: "" },
}).auth.login("LoginLocalUser", {
  username: "admin",
  password: process.env.KOMODO_PASSWORD,
});
if (login.type !== "Jwt") throw new Error("Needs the second factor");

const komodo = KomodoClient(url, {
  type: "jwt",
  params: { jwt: login.data.jwt },
});

// Inferred as Types.ServerListItem[]
const servers = await komodo.read("ListServers", {});

// Inferred as Types.Server
const server = await komodo.read("GetServer", {
  server: servers[0].name,
});
```
