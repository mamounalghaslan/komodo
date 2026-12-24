// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  deletedResourceName,
  isReadOfDeleted,
  rememberDeletedId,
  rememberDeletedResource,
} from "./deleted-resources.ts";

test("a deleted resource keeps its name, by id", () => {
  assert.equal(deletedResourceName("a1"), undefined);
  rememberDeletedResource({ _id: { $oid: "a1" }, name: "sync-a" });
  assert.equal(deletedResourceName("a1"), "sync-a");
  // Not a resource (a failed or unexpected answer): nothing kept.
  for (const answer of [undefined, null, "", {}, { name: "x" }, { _id: {} }]) {
    rememberDeletedResource(answer);
  }
  assert.equal(deletedResourceName("undefined"), undefined);
});

test("only the last deletes are kept", () => {
  for (let i = 0; i < 150; i++) {
    rememberDeletedResource({ _id: { $oid: `id-${i}` }, name: `name-${i}` });
  }
  assert.equal(deletedResourceName("id-0"), undefined);
  assert.equal(deletedResourceName("id-49"), undefined);
  assert.equal(deletedResourceName("id-50"), "name-50");
  assert.equal(deletedResourceName("id-149"), "name-149");
});

test("no read is sent for a deleted server", () => {
  assert.equal(isReadOfDeleted({ server: "gone" }), false);
  rememberDeletedId("gone");
  assert.equal(isReadOfDeleted({ server: "gone" }), true);
  assert.equal(isReadOfDeleted({ server: "there" }), false);
  assert.equal(isReadOfDeleted({}), false);
  assert.equal(isReadOfDeleted(undefined), false);
  // Deleted in this tab: the answer of the write tells.
  rememberDeletedResource({ _id: { $oid: "mine" }, name: "a" });
  assert.equal(isReadOfDeleted({ server: "mine" }), true);
});
