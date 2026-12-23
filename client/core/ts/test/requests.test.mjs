// Run with `npm test` (builds first): the tests use the built client.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { KomodoClient } from "../dist/lib.js";

/** A local http server answering with `handle`, and its url. */
async function server(handle) {
  const requests = [];
  const http = createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => (body += chunk));
    req.on("end", () => {
      requests.push({ url: req.url, headers: req.headers, body });
      handle(req, res);
    });
  });
  await new Promise((resolve) => http.listen(0, "127.0.0.1", resolve));
  const { port } = http.address();
  return { url: `http://127.0.0.1:${port}`, requests, http };
}

const komodo_at = (url) =>
  KomodoClient(url, { type: "jwt", params: { jwt: "J-jwt" } });

/**
 * `globalThis.fetch` replaced while `run` runs: every call is recorded
 * as `{ url, init }` and answered with `answer(url)`.
 */
async function recordingFetch(answer, run) {
  const calls = [];
  const original = globalThis.fetch;
  globalThis.fetch = async (input, init) => {
    calls.push({ url: String(input), init });
    return answer(String(input));
  };
  try {
    await run();
  } finally {
    globalThis.fetch = original;
  }
  return calls;
}

/**
 * A request goes out with the login token, cookies included
 * (`credentials: "include"`), and no redirect followed: a 307 / 308
 * would send the body again.
 */
test("a request carries its credential and follows no redirect", async () => {
  const answer = () => Response.json({ version: "3.0.0" });
  const calls = await recordingFetch(answer, async () => {
    const client = komodo_at("http://komodo.test");
    assert.deepEqual(await client.read("GetVersion", {}), {
      version: "3.0.0",
    });
  });
  assert.equal(calls.length, 1);
  const [{ url, init }] = calls;
  assert.equal(url, "http://komodo.test/read/GetVersion");
  assert.equal(init.method, "POST");
  assert.equal(init.credentials, "include");
  assert.equal(init.redirect, "error");
  assert.deepEqual(Object.fromEntries(new Headers(init.headers)), {
    authorization: "J-jwt",
    "content-type": "application/json",
  });
});

test("a redirect is refused, not followed", async () => {
  const target = await server((_req, res) => res.end("{}"));
  const komodo = await server((_req, res) => {
    res.writeHead(307, { location: `${target.url}/read/GetVersion` });
    res.end();
  });
  try {
    await assert.rejects(komodo_at(komodo.url).read("GetVersion", {}), (e) => {
      assert.equal(e.status, 1);
      return true;
    });
    assert.equal(komodo.requests.length, 1);
    assert.equal(komodo.requests[0].headers.authorization, "J-jwt");
    assert.equal(target.requests.length, 0);
  } finally {
    target.http.close();
    komodo.http.close();
  }
});

/**
 * Core's own error body is marked (`server`), a proxy's page isn't:
 * only Core's 401 / 403 say something about the credentials.
 */
test("core's errors are told from a proxy's", async () => {
  let answer;
  const komodo = await server((_req, res) => answer(res));
  try {
    answer = (res) => {
      res.writeHead(401, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "Invalid user credentials", trace: [] }));
    };
    await assert.rejects(komodo_at(komodo.url).read("GetVersion", {}), (e) => {
      assert.equal(e.status, 401);
      assert.equal(e.server, true);
      assert.equal(e.result.error, "Invalid user credentials");
      return true;
    });
    answer = (res) => {
      res.writeHead(401, { "content-type": "text/html" });
      res.end("<html>Sign in to the gateway</html>");
    };
    await assert.rejects(komodo_at(komodo.url).read("GetVersion", {}), (e) => {
      assert.equal(e.status, 401);
      assert.equal(e.server, undefined);
      return true;
    });
  } finally {
    komodo.http.close();
  }
});
