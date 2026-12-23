// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { diffLines, lineRuns, listPerLine } from "./line-diff.ts";

/** The lines marked on each side. */
const marked = (original, modified) => {
  const a = [...original];
  const b = [...modified];
  const { removed, added } = diffLines(a, b);
  return [
    a.filter((_, i) => removed[i]).join(""),
    b.filter((_, i) => added[i]).join(""),
  ];
};

test("only the lines which differ are marked", () => {
  assert.deepEqual(marked("abcde", "abcde"), ["", ""]);
  assert.deepEqual(marked("abcde", "abXde"), ["c", "X"]);
  assert.deepEqual(marked("abc", "abcd"), ["", "d"]);
  assert.deepEqual(marked("abc", "bc"), ["a", ""]);
  assert.deepEqual(marked("", "ab"), ["", "ab"]);
  assert.deepEqual(marked("ab", ""), ["ab", ""]);
  assert.deepEqual(marked("abcdefg", "aXcdeYg"), ["bf", "XY"]);
});

test("a repeated line counts as often as it occurs", () => {
  assert.deepEqual(marked("aaa", "aaaa"), ["", "a"]);
  assert.deepEqual(marked("x}y}", "x}}"), ["y", ""]);
  assert.deepEqual(marked("}}", "}a}}"), ["", "a}"]);
});

test("a moved line is removed in one place and added in the other", () => {
  assert.deepEqual(marked("mabc", "abcm"), ["m", "m"]);
  assert.deepEqual(marked("abcd", "acbd"), ["b", "b"]);
});

test("thousands of lines are quick, also with many changes", () => {
  const original = Array.from({ length: 3000 }, (_, i) => `line ${i}`);
  const modified = original.map((line, i) => (i % 10 ? line : `${line}!`));
  const started = performance.now();
  const { removed, added } = diffLines(original, modified);
  assert.ok(performance.now() - started < 2000);
  assert.equal(removed.filter(Boolean).length, 300);
  assert.equal(added.filter(Boolean).length, 300);
});

test("two long texts with nothing to match are marked whole", () => {
  const original = ["same", ...Array.from({ length: 5000 }, (_, i) => `a${i}`)];
  const modified = ["same", ...Array.from({ length: 5000 }, (_, i) => `b${i}`)];
  const { removed, added } = diffLines(original, modified);
  assert.equal(removed.filter(Boolean).length, 5000);
  assert.equal(added.filter(Boolean).length, 5000);
  assert.equal(removed[0], false);
});

test("lines are grouped by whether they changed", () => {
  assert.deepEqual(lineRuns(["a", "b", "c", "d"], [false, true, true, false]), [
    { changed: false, lines: ["a"] },
    { changed: true, lines: ["b", "c"] },
    { changed: false, lines: ["d"] },
  ]);
});

test("a list on one line is shown one entry per line", () => {
  assert.equal(listPerLine('["/a","/b"]'), '[\n  "/a",\n  "/b"\n]');
  // Anything else stays as it is.
  for (const text of ["[]", "[not json", "a\nb", '{"a":1}', "[1,\n2]", ""]) {
    assert.equal(listPerLine(text), text);
  }
});
