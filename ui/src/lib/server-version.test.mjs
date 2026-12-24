// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { serverVersionMismatch } from "./server-version.ts";

test("a version mismatch needs both versions known", () => {
  assert.equal(serverVersionMismatch("v2.4.0", "v2.3.1"), true);
  assert.equal(serverVersionMismatch("v2.4.0", "v2.4.0"), false);
  assert.equal(serverVersionMismatch("3.0.0", "3.0.0"), false);
  assert.equal(serverVersionMismatch("3.0.0", "2.4.0"), true);
  // Not known (yet): no mismatch shown.
  assert.equal(serverVersionMismatch(undefined, "v2.3.1"), false);
  assert.equal(serverVersionMismatch("v2.4.0", undefined), false);
  assert.equal(serverVersionMismatch("v2.4.0", ""), false);
});
