// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { fmtUsedOfTotal, usagePercent } from "./stats.ts";

test("usage of an unknown or zero total is unknown, not NaN or 0", () => {
  assert.equal(usagePercent(undefined, undefined), undefined);
  assert.equal(usagePercent(0, 0), undefined);
  assert.equal(usagePercent(5, 0), undefined);
  assert.equal(usagePercent(undefined, 10), 0);
  assert.equal(usagePercent(2.5, 10), 25);
});

test("used of total is short, in the unit of the total", () => {
  assert.equal(fmtUsedOfTotal(70.6, 79.6), "71/80 GB");
  assert.equal(fmtUsedOfTotal(0, 24), "0/24 GB");
  assert.equal(fmtUsedOfTotal(6042, 7475), "5.9/7.3 TB");
});
