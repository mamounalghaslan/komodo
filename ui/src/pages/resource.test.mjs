// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const source = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("the server page starts over for the next server", () => {
  // The route keeps the page mounted: without the key, the confirm
  // dialog opened for one Server saved its refused key on the next.
  assert.match(source("resource.tsx"), /<ServerPage key=\{id\} id=\{id\} \/>/);
});

test("a Server's public key field follows the saved key, also to none", () => {
  // Set under a condition, the field kept the key which was cleared
  // elsewhere, and offered to save it again.
  assert.match(
    source("../resources/server/config.tsx"),
    /useEffect\(\(\) => setPublicKey\(pinned\), \[pinned\]\);/,
  );
});
