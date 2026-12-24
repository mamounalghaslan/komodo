// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { configText, fieldName } from "./config-text.ts";

test("field names", () => {
  assert.equal(fieldName("duration_minutes"), "Duration minutes");
  assert.equal(fieldName("insecure_tls"), "Insecure TLS");
  assert.equal(fieldName("cpu"), "CPU");
});

test("a list has a line for each entry", () => {
  assert.equal(configText('["/a","/b"]'), "/a\n/b");
  assert.equal(configText("[]"), "None");
});

test("objects are names and values, without the empty ones", () => {
  const window = (name) => ({
    name,
    description: "",
    schedule_type: "Daily",
    hour: 5,
    enabled: true,
  });
  assert.equal(
    configText(JSON.stringify([window("A"), window("B")])),
    `Name: A
Schedule type: Daily
Hour: 5
Enabled: Yes

Name: B
Schedule type: Daily
Hour: 5
Enabled: Yes`,
  );
  assert.equal(
    configText('{"type":"Custom","params":{"warning":70,"critical":90}}'),
    "Custom\nWarning: 70\nCritical: 90",
  );
  assert.equal(
    configText('{"mounts":["/a"],"limits":{"warning":70,"critical":90}}'),
    "Mounts:\n  /a\nLimits:\n  Warning: 70\n  Critical: 90",
  );
});

test("any other text stays as it is", () => {
  for (const text of ["", "[not json", "a\nb", "http://host:8120", "5"]) {
    assert.equal(configText(text), text);
  }
});
