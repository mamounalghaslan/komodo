// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { ENROLLED_LABEL, postQuantumLabel } from "./post-quantum.ts";

test("a badge without a header says what the key is enrolled for", () => {
  assert.equal(postQuantumLabel("fp"), ENROLLED_LABEL);
  assert.equal(ENROLLED_LABEL, "Post-quantum enrolled");
  for (const fingerprint of ["", null, undefined]) {
    assert.equal(postQuantumLabel(fingerprint), "Not post-quantum enrolled");
  }
});
