// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { rotatedServers } from "./key-rotation.ts";

const servers = [
  { id: "1", name: "h100-01" },
  { id: "2", name: "h100-02" },
  { id: "3", name: "h100" },
];

// As Core writes it (bin/core/src/api/execute/maintenance.rs).
const bold = (name) => `<span style="font-weight: bolder">${name}</span>`;

const update = (operation, target, stage, stdout, success = true) => ({
  operation,
  target,
  logs: [{ stage, stdout, stderr: "", success }],
});

test("the daily rotation counts for the servers it rotated", () => {
  const log = [
    "",
    `Rotated keys for ${bold("h100-01")} ✅`,
    `Skipping ${bold("h100-02")}: Server Not Ok ⚠️`,
  ].join("\n");
  assert.deepEqual(
    rotatedServers(
      update(
        "RotateAllServerKeys",
        { type: "System", id: "" },
        "Rotate Server Keys",
        log,
      ),
      servers,
    ),
    ["1"],
  );
});

test("the rotation of one server counts for it", () => {
  const target = { type: "Server", id: "2" };
  const one = (stage, stdout, success) =>
    rotatedServers(
      update("UpdateServerKey", target, stage, stdout, success),
      servers,
    );
  // As it is written now, and as an Update of 2.4 has it.
  for (const agent of ["The agent", "Periphery"]) {
    assert.deepEqual(
      one(
        "Rotate Server Keys",
        `${agent} switched to a new key pair, public key ${bold("MCow")}`,
      ),
      ["2"],
    );
  }
  // The key is unchanged, or was only typed in.
  assert.deepEqual(
    one(
      "Rotate Server Keys",
      "The agent's private key is given inline (not a key file), so it isn't rotated. The public key is unchanged.",
    ),
    [],
  );
  assert.deepEqual(one("Update Server Public Key", "Changed"), []);
});
