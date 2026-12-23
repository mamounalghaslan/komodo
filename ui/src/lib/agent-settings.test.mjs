// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { agentSettings } from "./agent-settings.ts";

test("the settings of a new server's agent are TOML", () => {
  assert.equal(
    agentSettings({
      coreAddress: "https://komodo.example.com",
      name: "h100-01",
      onboardingKey: "MC4CAQ=",
    }),
    [
      'core_addresses = ["https://komodo.example.com"]',
      'connect_as = "h100-01"',
      'onboarding_key = "MC4CAQ="',
    ].join("\n"),
  );
});

test("a name can't end the string it is written in", () => {
  assert.match(
    agentSettings({ coreAddress: "", name: 'a"\nb\\', onboardingKey: "" }),
    /^connect_as = "a\\"\\nb\\\\"$/m,
  );
});
