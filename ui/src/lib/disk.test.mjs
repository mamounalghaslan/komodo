// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  fmtBytes,
  fmtDaysAgo,
  groupItems,
  imageText,
  needsTyping,
} from "./disk.ts";

const item = (kind, id, more) => ({
  kind,
  id,
  name: id,
  tags: [],
  count: 1,
  bytes: 0,
  blocked_by: [],
  origin: "Unknown",
  ...more,
});

const scan = (server, items) => ({
  server_id: `id-${server}`,
  server_name: server,
  run_id: "run",
  started_at: 0,
  items,
  notes: [],
});

test("bytes are shown in the unit which fits", () => {
  for (const [bytes, text] of [
    [0, "0"],
    [1, "1 KB"],
    [209715200, "200 MB"],
    [59055800320, "55 GB"],
    // Never "1024 MB".
    [1024 ** 3 - 1, "1 GB"],
    [1.5 * 1024 ** 4, "1.5 TB"],
  ]) {
    assert.equal(fmtBytes(bytes), text);
  }
});

test("the last use is shown in days, then months", () => {
  const now = Date.UTC(2026, 11, 23, 12);
  const ago = (days) => fmtDaysAgo(now - days * 86_400_000, now);
  assert.equal(fmtDaysAgo(undefined, now), "Unknown");
  assert.equal(ago(0.2), "Today");
  assert.equal(ago(1.5), "Yesterday");
  assert.equal(ago(33), "33 days ago");
  assert.equal(ago(158), "5 months ago");
  // A server's clock ahead of this one.
  assert.equal(ago(-1), "Today");
});

test("the stopped containers of a project are one row per server", () => {
  const asr = Array.from({ length: 8 }, (_, i) =>
    item("Container", `asr-${i}`, {
      project: "asr",
      bytes: 10,
      last_used_at: i,
    }),
  );
  const rows = groupItems([scan("h100-01", asr), scan("l40s-01", [asr[0]])]);
  assert.deepEqual(
    rows.map((r) => [r.server_name, r.name, r.count, r.bytes]),
    [
      ["h100-01", "asr", 8, 80],
      ["l40s-01", "asr", 1, 10],
    ],
  );
  assert.equal(rows[0].last_used_at, 7);
  // What a cleanup of the row asks for.
  assert.deepEqual(
    rows[0].items.map(({ id }) => id),
    asr.map(({ id }) => id),
  );
  assert.equal(new Set(rows.map((r) => r.id)).size, 2);
});

test("containers without a project are one row, apart from one named so", () => {
  const rows = groupItems([
    scan("a", [
      item("Container", "x"),
      item("Container", "y"),
      item("Container", "z", { project: "No project" }),
    ]),
  ]);
  assert.deepEqual(
    rows.map((r) => [r.name, r.project, r.count]),
    [
      ["No project", undefined, 2],
      ["No project", "No project", 1],
    ],
  );
  assert.notEqual(rows[0].id, rows[1].id);
});

test("the CI cache volumes are one row", () => {
  const rows = groupItems([
    scan("a", [
      item("CiCache", "runner-1-cache-a", { bytes: 1 }),
      item("CiCache", "runner-1-cache-b", { bytes: 2 }),
      item("BuildCache", "build-cache", {
        name: "Docker build cache",
        count: 142,
        bytes: 4,
      }),
    ]),
  ]);
  assert.deepEqual(
    rows.map((r) => [r.kind, r.name, r.count, r.bytes]),
    [
      ["CiCache", "GitLab CI cache volumes", 2, 3],
      ["BuildCache", "Docker build cache", 142, 4],
    ],
  );
});

test("each image and volume is a row, deleted ones are left out", () => {
  const rows = groupItems([
    scan("a", [
      item("Image", "sha256:1", { name: "nginx:1", project: "web" }),
      item("Image", "sha256:2", { name: "nginx:2", project: "web" }),
      item("Volume", "data"),
      item("Volume", "gone", { deleted_at: 5 }),
    ]),
  ]);
  assert.deepEqual(
    rows.map((r) => r.name),
    ["nginx:1", "nginx:2", "data"],
  );
});

test("an image says where it came from", () => {
  const image = (more) => imageText(item("Image", "a", more));
  assert.equal(
    image({ origin: "Pulled", registry: "docker.io" }),
    "Was pulled from docker.io",
  );
  assert.equal(image({ origin: "Pulled" }), "Was pulled from a registry");
  assert.equal(image({ origin: "Built" }), "Built here, may be the only copy");
  assert.equal(
    image({ origin: "Unknown" }),
    "Origin unknown, may be the only copy",
  );
});

test("what may be the only copy needs typing", () => {
  const pulled = item("Image", "a", { origin: "Pulled" });
  const harmless = [
    pulled,
    item("Container", "c"),
    item("BuildCache", "build-cache"),
    item("CiCache", "runner-1-cache-a"),
  ];
  assert.equal(needsTyping([]), false);
  assert.equal(needsTyping(harmless), false);
  for (const risky of [
    item("Volume", "v"),
    item("Image", "b", { origin: "Built" }),
    item("Image", "b"),
  ]) {
    assert.equal(needsTyping([...harmless, risky]), true);
  }
});
