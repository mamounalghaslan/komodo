// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { plainMessage, plainTitle, withPlainErrors } from "./plain-errors.ts";

test("a title says what failed, not which request", () => {
  for (const [title, plain] of [
    ["Login request LoginLocalUser failed", "Login failed"],
    [
      "Manage auth request UpdatePassword failed",
      "The password was not changed",
    ],
    ["Write request DeleteServer failed", "Delete server failed"],
    ["Execute request TestAlerter failed", "Test alert destination failed"],
    ["Log in again to continue", "Log in again to continue"],
  ]) {
    assert.equal(plainTitle(title), plain);
  }
});

test("a text doesn't point to the console, or name requests", () => {
  assert.equal(
    plainMessage("Invalid login | See console for details"),
    "Invalid login",
  );
  assert.equal(plainMessage("See console for details"), "Try again.");
  // As mogh_auth_server has it.
  assert.equal(
    plainMessage(
      "The provided code was not valid. Please try BeginTotpEnrollment flow again. | See console for details",
    ),
    "The provided code was not valid.",
  );
  assert.equal(plainMessage("Saved."), "Saved.");
});

test("a passkey the browser refuses: what can be done", () => {
  const shown = [];
  const show = withPlainErrors((data) => shown.push(data.message));
  // As mogh_ui has them.
  for (const title of [
    "Failed to create passkey",
    "Failed to select passkey",
  ]) {
    show({ title, message: "See console for details" });
  }
  assert.equal(shown.length, 2);
  for (const message of shown) {
    assert.match(message, /^Try again\./);
    assert.match(message, /https/);
    assert.match(message, /KOMODO_HOST/);
  }
});

test("what isn't text is shown as it is", () => {
  const shown = [];
  const node = { type: "b" };
  withPlainErrors((data, store) => shown.push([data, store]))(
    { title: "Write request RenameServer failed", message: node, color: "red" },
    "store",
  );
  assert.deepEqual(shown, [
    [{ title: "Rename server failed", message: node, color: "red" }, "store"],
  ]);
});
