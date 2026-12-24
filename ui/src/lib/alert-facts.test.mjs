// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { alertDisk, alertFacts, closeNote } from "./alert-facts.ts";

const server = { id: "s1", name: "web-1", region: "" };

test("a disk alert names the disk and its usage", () => {
  const alert = {
    type: "ServerDisk",
    data: { ...server, path: "/data", used_gb: 96, total_gb: 100 },
  };
  assert.equal(alertDisk(alert), "/data at 96%");
  assert.deepEqual(alertFacts(alert), [
    { label: "Disk", value: "/data" },
    { label: "Usage", value: "96%, 96 of 100 GB" },
  ]);
  // A total of 0 is no NaN.
  alert.data.total_gb = 0;
  assert.equal(alertDisk(alert), "/data at 0%");
});

test("an offline server has its error and the causes", () => {
  const alert = {
    type: "ServerUnreachable",
    data: {
      ...server,
      region: "eu",
      err: { error: "No answer", trace: ["refused", "port 8120"] },
      unwatched: false,
    },
  };
  assert.equal(alertDisk(alert), undefined);
  assert.deepEqual(alertFacts(alert), [
    { label: "Region", value: "eu" },
    { label: "Error", value: "No answer" },
    { label: "Caused by", value: "refused\nport 8120" },
  ]);
  assert.deepEqual(alertFacts({ type: "ServerUnreachable", data: server }), []);
});

test("a failed job has the reason", () => {
  const data = { job: "BackupDatabase", update_id: "u1", reason: "disk full" };
  assert.deepEqual(alertFacts({ type: "JobFailed", data }), [
    { label: "Reason", value: "disk full" },
  ]);
});

test("the kinds of older versions are readable too", () => {
  const data = {
    ...server,
    percentage: 91.234,
    used_gb: 1.5,
    images: ["a", "b"],
    from: "Running",
    to: null,
    nested: { a: 1 },
  };
  assert.deepEqual(alertFacts({ type: "StackStateChange", data }), [
    { label: "Percentage", value: "91.2%" },
    { label: "Used GB", value: "1.5 GB" },
    { label: "Images", value: "a, b" },
    { label: "From", value: "Running" },
    { label: "Nested", value: '{\n  "a": 1\n}' },
  ]);
});

test("closing says when a new one opens", () => {
  assert.match(closeNote("ServerDisk"), /if its cause is still there/);
  assert.match(closeNote("JobFailed"), /when the job fails again/);
  // Not while the same outage goes on, see Core's offline.rs.
  assert.match(closeNote("ServerUnreachable"), /answered and goes offline/);
});
