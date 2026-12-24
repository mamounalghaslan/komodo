// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { shownLog } from "./shown-log.ts";

const log = (stdout, stderr, success = true) => ({ stdout, stderr, success });

test("a log shows the wanted stream, or the only one there is", () => {
  const shown = (log, wanted) => {
    const { stream, canSwitch, text } = shownLog(log, wanted, false);
    return [stream, canSwitch, text];
  };
  assert.deepEqual(shown(log("a", "b"), "stderr"), ["stderr", true, "b"]);
  assert.deepEqual(shown(log("a", "b"), "stdout"), ["stdout", true, "a"]);
  assert.deepEqual(shown(log("", "b"), "stdout"), ["stderr", false, "b"]);
  assert.deepEqual(shown(log("a", ""), "stderr"), ["stdout", false, "a"]);
  assert.deepEqual(shown(undefined, "stderr"), ["stderr", false, undefined]);
});

test("a search shows what it found, and what it says about itself", () => {
  const plain = "'main(' was searched for as plain text";
  assert.deepEqual(shownLog(log("", `${plain}\n`), "stderr", true), {
    stream: "stdout",
    canSwitch: false,
    text: "",
    empty: "No lines match",
    note: { text: plain, failed: false },
  });
  const stopped = shownLog(log("a", "stopped", false), "stdout", true);
  assert.equal(stopped.text, "a");
  assert.deepEqual(stopped.note, { text: "stopped", failed: true });
  assert.equal(shownLog(log("a", ""), "stdout", true).note, undefined);
});

test("only a finished search tells that no line matches", () => {
  const empty = (log, searching) => shownLog(log, "stdout", searching).empty;
  assert.equal(empty(log("", ""), true), "No lines match");
  assert.equal(empty(log("", "stopped", false), true), "");
  assert.equal(empty(undefined, true), "");
  assert.equal(empty(log("", ""), false), "No log.");
});

test("a log which failed part way says why, on either stream", () => {
  const failed = log("a", "a warning\ndocker stopped\n", false);
  assert.deepEqual(shownLog(failed, "stdout", false).note, {
    text: "docker stopped",
    failed: true,
  });
  // There it is the last line of the text.
  assert.equal(shownLog(failed, "stderr", false).note, undefined);
  assert.equal(shownLog(log("a", "b"), "stdout", false).note, undefined);
});

test("a refused request says why", () => {
  for (const searching of [true, false]) {
    const { note, text } = shownLog(undefined, "stdout", searching, "too long");
    assert.deepEqual(note, { text: "too long", failed: true });
    assert.equal(text, undefined);
  }
});
