// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  kindsWhenSwitchedOn,
  liveKinds,
  sameServerFilter,
  serverFilter,
  withServerFilter,
} from "./alert-destination.ts";

const server = (id) => ({ type: "Server", id });
const stack = { type: "Stack", id: "old" };

test("the lists are read as one filter of servers", () => {
  const read = (resources, except_resources) =>
    serverFilter({ resources, except_resources });
  assert.deepEqual(read([], []), { mode: "All", servers: [] });
  assert.deepEqual(serverFilter({}), { mode: "All", servers: [] });
  assert.deepEqual(read([server("a")], []), { mode: "Only", servers: ["a"] });
  assert.deepEqual(read([], [server("a")]), { mode: "Except", servers: ["a"] });
  // Core leaves out what is in both.
  assert.deepEqual(read([server("a"), server("b")], [server("b")]), {
    mode: "Only",
    servers: ["a"],
  });
  // An entry of a removed type excludes no server, but limits to itself.
  assert.deepEqual(read([], [stack]), { mode: "All", servers: [] });
  assert.deepEqual(read([stack], []), { mode: "Only", servers: [] });
});

test("a filter is written, and read back the same", () => {
  for (const filter of [
    { mode: "All", servers: [] },
    { mode: "Only", servers: ["a", "b"] },
    { mode: "Except", servers: ["a"] },
  ]) {
    for (const before of [
      {},
      { resources: [server("x")], except_resources: [server("y")] },
      { resources: [stack, server("x")], except_resources: [stack] },
    ]) {
      assert.deepEqual(serverFilter(withServerFilter(before, filter)), filter);
    }
  }
});

test("entries of removed types are kept, unless they contradict", () => {
  const before = { resources: [stack], except_resources: [stack] };
  assert.deepEqual(withServerFilter(before, { mode: "Only", servers: ["a"] }), {
    resources: [stack, server("a")],
    except_resources: [stack],
  });
  // With an entry left in `resources`, it wouldn't be for all servers.
  assert.deepEqual(withServerFilter(before, { mode: "All", servers: [] }), {
    resources: [],
    except_resources: [stack],
  });
});

test("the order of the servers is no change", () => {
  const only = (...servers) => ({ mode: "Only", servers });
  assert.equal(sameServerFilter(only("a", "b"), only("b", "a")), true);
  assert.equal(sameServerFilter(only("a"), only("b")), false);
  assert.equal(
    sameServerFilter(only("a"), { mode: "Except", servers: ["a"] }),
    false,
  );
});

test("a limited destination gets the live kinds of its list", () => {
  // Not limited.
  assert.equal(liveKinds(undefined), undefined);
  assert.equal(liveKinds([]), undefined);
  assert.deepEqual(liveKinds(["ServerDisk"]), ["ServerDisk"]);
  assert.deepEqual(liveKinds(["ServerUnreachable", "ServerCpu"]), [
    "ServerUnreachable",
  ]);
  // Always in the order of the names, whatever the order of the list.
  assert.deepEqual(liveKinds(["JobFailed", "ServerDisk"]), [
    "ServerDisk",
    "JobFailed",
  ]);
  assert.deepEqual(liveKinds(["BuildFailed"]), []);
});

test("a destination without a live kind is for all once switched on", () => {
  assert.deepEqual(kindsWhenSwitchedOn(["BuildFailed", "ServerCpu"]), []);
  for (const kinds of [
    undefined,
    [],
    ["ServerDisk"],
    ["ServerCpu", "ServerUnreachable"],
  ]) {
    assert.equal(kindsWhenSwitchedOn(kinds), kinds);
  }
});
