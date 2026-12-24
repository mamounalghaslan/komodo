// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  agentConfigLines,
  agentEnvLines,
  agentInstallCommand,
} from "./agent-settings.ts";

const agent = {
  coreAddress: "https://komodo.example.com",
  name: "h100-01",
  onboardingKey: "MC4CAQ+/=",
};

test("the installer gets everything but the key on its command line", () => {
  const command = agentInstallCommand(agent);
  assert.match(
    command,
    / --core-address https:\/\/komodo\.example\.com --connect-as h100-01 /,
  );
  assert.ok(!command.includes(agent.onboardingKey));
  // `read` takes the next line of a pasted text for the key, unless the
  // shell has to read all lines before it runs the first.
  for (const line of command.split("\n").slice(0, -1)) {
    assert.match(line, /(&&|\\)$/);
  }
});

test("a name can't end the word it is written in, in the shell", () => {
  const command = (name) => agentInstallCommand({ ...agent, name });
  assert.ok(command("a b; $(id)").includes(" --connect-as 'a b; $(id)' "));
  assert.ok(command("it's").includes(` --connect-as 'it'\\''s' `));
});

test("the lines for periphery.env", () => {
  assert.equal(
    agentEnvLines(agent),
    [
      "PERIPHERY_CORE_ADDRESS=https://komodo.example.com",
      "PERIPHERY_CONNECT_AS=h100-01",
      "PERIPHERY_ONBOARDING_KEY=MC4CAQ+/=",
    ].join("\n"),
  );
  // Compose would take the first for a variable, the second for a comment.
  assert.match(
    agentEnvLines({ ...agent, name: "a $b #c" }),
    /^PERIPHERY_CONNECT_AS='a \$b #c'$/m,
  );
  assert.match(
    agentEnvLines({ ...agent, name: "it's" }),
    /^PERIPHERY_CONNECT_AS='it\\'s'$/m,
  );
});

test("a name can't end the string it is written in, in the config", () => {
  assert.match(
    agentConfigLines({ ...agent, name: 'a"\nb\\' }),
    /^connect_as = "a\\"\\nb\\\\"$/m,
  );
});

test("the config lines have the names the installer writes", () => {
  // It fills in the lines of this file which start with `# <name> =`.
  // Under another name of the same setting, the agent would find it
  // twice and not start.
  const template = readFileSync(
    new URL("../../../config/periphery.config.toml", import.meta.url),
    "utf8",
  ).split("\n");
  const lines = agentConfigLines(agent).split("\n");
  assert.equal(lines.length, 3);
  for (const line of lines) {
    const name = line.split(" = ")[0];
    assert.equal(
      template.filter((line) => line.startsWith(`# ${name} =`)).length,
      1,
      name,
    );
  }
});
