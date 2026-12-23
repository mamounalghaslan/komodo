// Run with `npm test` (builds first): the tests use the built client.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CancelToken, KomodoClient } from "../dist/lib.js";

/** Node's own WebSocket, which the fakes below replace. */
const NodeWebSocket = globalThis.WebSocket;

/**
 * Stands in for the WebSocket: every socket answers the login with the
 * next of `replies` (the last one over and over), as Core answers a
 * login it refuses, and then closes.
 */
function fakeCore(replies) {
  const sockets = [];
  globalThis.WebSocket = class extends EventTarget {
    constructor(url) {
      super();
      this.url = url;
      this.reply = replies[Math.min(sockets.length, replies.length - 1)];
      sockets.push(this);
      setTimeout(() => this.dispatchEvent(new Event("open")), 0);
    }
    send(login) {
      assert.deepEqual(JSON.parse(login), {
        type: "Jwt",
        params: { jwt: "J-jwt" },
      });
      setTimeout(() => {
        this.dispatchEvent(new MessageEvent("message", { data: this.reply }));
        this.close();
      }, 0);
    }
    close() {
      if (this.closed) return;
      this.closed = true;
      setTimeout(() => this.dispatchEvent(new Event("close")), 0);
    }
  };
  return sockets;
}

const komodo_at = (url) =>
  KomodoClient(url, {
    type: "jwt",
    params: { jwt: "J-jwt" },
  });

const komodo = () => komodo_at("http://komodo.test");

/** The subscription's end, or "still running" after `ms` (then cancelled). */
async function endWithin(subscribe, ms) {
  const cancel = new CancelToken();
  let timer;
  const end = await Promise.race([
    subscribe(cancel),
    new Promise((resolve) => {
      timer = setTimeout(() => resolve("still running"), ms);
    }),
  ]);
  clearTimeout(timer);
  cancel.cancel();
  return end;
}

for (const [reply, status] of [
  ["[401 Unauthorized]: Invalid user credentials", 401],
  ["[403 Forbidden]: ip not allowed", 403],
]) {
  test(`a refused login (${status}) is not retried`, async () => {
    const sockets = fakeCore([reply]);
    const invalid = [];
    const end = await endWithin(
      (cancel) =>
        komodo().subscribe_to_update_websocket({
          on_update: () => {},
          on_invalid_user: (message) => invalid.push(message),
          retry_timeout_ms: 10,
          cancel,
        }),
      5_000,
    );
    assert.deepEqual(end, { type: "Refused", status, message: reply });
    assert.equal(sockets.length, 1);
    assert.deepEqual(invalid, [reply]);
  });
}

test("a login refused for now is retried", async () => {
  const sockets = fakeCore(["[429 Too Many Requests]: Too many attempts"]);
  const cancel = new CancelToken();
  const subscription = komodo().subscribe_to_update_websocket({
    on_update: () => {},
    retry_timeout_ms: 10,
    cancel,
  });
  while (sockets.length < 2) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  cancel.cancel();
  assert.deepEqual(await subscription, { type: "Cancelled" });
});

/** `subscribe` with its rejection as `{ rejected }`, ended within a second. */
const settleWithin = (subscribe) =>
  endWithin(
    (cancel) => subscribe(cancel).catch((rejected) => ({ rejected })),
    1_000,
  );

const subscribeWith = (client) => (cancel) =>
  client.subscribe_to_update_websocket({
    on_update: () => {},
    retry_timeout_ms: 10,
    cancel,
  });

/**
 * It would fail every try the same way, so it rejects instead of being
 * retried (and logged) every `retry_timeout_ms` forever.
 */
test("a url the WebSocket refuses ends the subscription at once", async () => {
  globalThis.WebSocket = NodeWebSocket;
  const end = await settleWithin(subscribeWith(komodo_at("komodo.test")));
  assert.equal(end.rejected?.name, "SyntaxError", String(end));
});

test("a trailing slash of the url is trimmed", async () => {
  const sockets = fakeCore(["[401 Unauthorized]: Invalid user credentials"]);
  await KomodoClient("http://komodo.test//", {
    type: "jwt",
    params: { jwt: "J-jwt" },
  }).subscribe_to_update_websocket({ on_update: () => {} });
  assert.equal(sockets[0].url, "ws://komodo.test/ws/update");
});
