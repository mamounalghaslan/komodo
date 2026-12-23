// Run with: `npm test` (in `ui/`), or `node --test src/lib/parse.test.mjs`.
// Plain JS: the UI typechecks without Node's types. Node strips the
// types of `parse.ts` itself.

import { test } from "node:test";
import assert from "node:assert/strict";
import { parseKeyValue } from "./parse.ts";

test("key value: the value keeps everything after the first '=' / ':'", () => {
  assert.deepEqual(
    parseKeyValue(
      [
        "SIGTERM: graceful (drains queue)",
        "SIGINT: fast shutdown",
        "SIGHUP=reload: config only",
        "SIGQUIT = quit now",
        "- SIGUSR1: user one",
        '"SIGUSR2: user two"',
        'SIGKILL: "quoted label"',
        "SIGALRM alarm label",
        "SIGNONE",
        "  # SIGTERM: comment",
        "// SIGINT: comment",
        "SIGCONT: continue # end of line comment",
      ].join("\n"),
    ),
    [
      { key: "SIGTERM", value: "graceful (drains queue)" },
      { key: "SIGINT", value: "fast shutdown" },
      { key: "SIGHUP", value: "reload: config only" },
      { key: "SIGQUIT", value: "quit now" },
      { key: "SIGUSR1", value: "user one" },
      { key: "SIGUSR2", value: "user two" },
      { key: "SIGKILL", value: "quoted label" },
      { key: "SIGALRM", value: "alarm label" },
      { key: "SIGNONE", value: "" },
      { key: "SIGCONT", value: "continue" },
    ],
  );
  // The Deployment config's default (all commented out).
  assert.deepEqual(
    parseKeyValue("  # SIGTERM: sigterm label\n  # SIGQUIT: sigquit label\n"),
    [],
  );
});
