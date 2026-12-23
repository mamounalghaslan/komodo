// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { expiresAt } from "./expiry.ts";

const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.UTC(2026, 9, 8);

test("an expiry is that many days from now", () => {
  assert.equal(expiresAt(1, NOW), NOW + DAY);
  assert.equal(expiresAt(30, NOW), NOW + 30 * DAY);
});
