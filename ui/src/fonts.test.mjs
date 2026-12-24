// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { compile } from "sass-embedded";

const { css } = compile(new URL("fonts.scss", import.meta.url).pathname);
const urls = [...css.matchAll(/url\("(.+?)"\)/g)].map((m) => m[1]);

test("every font file is the app's own, and used", () => {
  const files = readdirSync(new URL("../public/fonts", import.meta.url));
  assert.deepEqual(
    [...new Set(urls)].sort(),
    files
      .filter((file) => file.endsWith(".woff2"))
      .map((file) => `/fonts/${file}`)
      .sort(),
  );
  const index = readFileSync(new URL("../index.html", import.meta.url), "utf8");
  assert.ok(urls.includes(index.match(/href="(\/fonts\/.+?)"/)?.[1]));
});

test("each character is in one file: the letters or the icons", () => {
  const ranges = [...css.matchAll(/unicode-range: (.+?);/g)].map((m) => m[1]);
  assert.equal(new Set(ranges).size, 2);
  const parts = [...new Set(ranges)]
    .join(",")
    .split(",")
    .map((range) =>
      range
        .trim()
        .replace("U+", "")
        .split("-")
        .map((code) => parseInt(code, 16)),
    )
    .map(([first, last = first]) => [first, last])
    .sort(([a], [b]) => a - b);
  // One after the other, but for the planes without characters.
  parts.slice(1).forEach(([first], i) => {
    const end = parts[i][1];
    assert.ok(first === end + 1 || (end === 0x1ffff && first === 0xf0000));
  });
});
