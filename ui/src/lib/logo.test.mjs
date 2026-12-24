// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { logoFile } from "./logo.ts";

const inPublic = (path) =>
  new URL(`../../public${path}`, import.meta.url);

const MINT = "#54E4BA";
const TEAL = "#007564";

test("the logo follows the page's theme, with files that are there", () => {
  for (const file of [
    (scheme) => logoFile(scheme),
    (scheme) => logoFile(scheme, true),
  ]) {
    const light = readFileSync(inPublic(file("light")), "utf8");
    const dark = readFileSync(inPublic(file("dark")), "utf8");
    assert.ok(light.includes(TEAL) && !light.includes(MINT), file("light"));
    assert.ok(dark.includes(MINT) && !dark.includes(TEAL), file("dark"));
  }
  assert.notEqual(logoFile("light"), logoFile("light", true));
});

test("the home screen's icons are there", () => {
  const { icons } = JSON.parse(
    readFileSync(inPublic("/manifest.json"), "utf8"),
  );
  assert.ok(icons.length);
  for (const { src } of icons) assert.ok(existsSync(inPublic(src)), src);
});
