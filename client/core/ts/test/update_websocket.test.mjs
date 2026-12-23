// Run with `npm test` (builds first): the tests use the built client.
import { test } from "node:test";
import assert from "node:assert/strict";
import { KomodoClient } from "../dist/lib.js";

/**
 * Connects with a WebSocket which answers the login with `replies`, as
 * Core does, and then closes. Resolves once closed, with the url and
 * what the callbacks were told.
 */
async function connect(replies, url = "http://komodo.test") {
  const original = globalThis.WebSocket;
  globalThis.WebSocket = class extends EventTarget {
    constructor(url) {
      super();
      this.url = url;
      setTimeout(() => this.dispatchEvent(new Event("open")), 0);
    }
    send(login) {
      assert.deepEqual(JSON.parse(login), {
        type: "Jwt",
        params: { jwt: "J-jwt" },
      });
      setTimeout(() => {
        for (const data of replies) {
          this.dispatchEvent(new MessageEvent("message", { data }));
        }
        this.dispatchEvent(new Event("close"));
      }, 0);
    }
  };
  const told = [];
  try {
    const client = KomodoClient(url, { type: "jwt", params: { jwt: "J-jwt" } });
    const socket = await new Promise((resolve) => {
      const socket = client.get_update_websocket({
        on_login: () => told.push(["login"]),
        on_update: (update) => told.push(["update", update.id]),
        on_invalid_user: (message) => told.push(["invalid", message]),
        on_close: () => resolve(socket),
      });
    });
    return { url: socket.url, told };
  } finally {
    globalThis.WebSocket = original;
  }
}

test("updates come in after the login", async () => {
  const update = {
    id: "u1",
    operation: "ScanDisk",
    target: { type: "Server", id: "s1" },
  };
  const { told } = await connect(["LOGGED_IN", JSON.stringify(update)]);
  assert.deepEqual(told, [["login"], ["update", "u1"]]);
});

test("a refused login and a login which ended are told", async () => {
  const refused = "[401 Unauthorized]: Invalid user credentials";
  assert.deepEqual((await connect([refused])).told, [["invalid", refused]]);
  const ended = JSON.stringify({ type: "INVALID_USER", msg: "Logged out" });
  assert.deepEqual((await connect(["LOGGED_IN", ended])).told, [
    ["login"],
    ["invalid", "Logged out"],
  ]);
});

test("a trailing slash of the url is trimmed", async () => {
  const { url } = await connect([], "http://komodo.test//");
  assert.equal(url, "ws://komodo.test/ws/update");
});
