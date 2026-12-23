// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { webhookPath } from "./webhook.ts";

const byId = { idOrName: "Id", id: "66f0c0ffee", name: "my app" };
const byName = { ...byId, idOrName: "Name" };

test("a name stays one path segment", () => {
  // Core routes `/stack/{id}/{option}`: a name with a `/` unencoded
  // added a segment, which matched nothing.
  assert.equal(
    webhookPath("stack", { ...byName, name: "team/app#1?x" }, "deploy"),
    "/stack/team%2Fapp%231%3Fx/deploy",
  );
});

test("the webhook paths", () => {
  assert.equal(webhookPath("build", byName), "/build/my%20app");
  assert.equal(webhookPath("repo", byId, "pull"), "/repo/66f0c0ffee/pull");
  assert.equal(
    webhookPath("stack", { ...byName, name: undefined }, "refresh"),
    "/stack/.../refresh",
  );
});
