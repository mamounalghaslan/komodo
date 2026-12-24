// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import {
  animationFile,
  firstRun,
  logoFile,
  nextRun,
  shownRun,
} from "./logo.ts";

const inPublic = (path) =>
  new URL(`../../public${path.split("?")[0]}`, import.meta.url);

const MINT = "#54E4BA";
const TEAL = "#007564";

test("the logo follows the page's theme, with files that are there", () => {
  for (const file of [
    (scheme) => logoFile(scheme),
    (scheme) => logoFile(scheme, true),
    (scheme) => animationFile({ scheme, run: 1 }),
  ]) {
    const light = readFileSync(inPublic(file("light")), "utf8");
    const dark = readFileSync(inPublic(file("dark")), "utf8");
    assert.ok(light.includes(TEAL) && !light.includes(MINT), file("light"));
    assert.ok(dark.includes(MINT) && !dark.includes(TEAL), file("dark"));
  }
  assert.notEqual(logoFile("light"), logoFile("light", true));
});

test("the login page plays the animation, but not with less motion", () => {
  assert.deepEqual(firstRun("dark", false, 1), { scheme: "dark", run: 1 });
  assert.equal(firstRun("dark", true, 1), undefined);
});

test("each run has its own address, or the browser shows its end", () => {
  assert.notEqual(
    animationFile({ scheme: "light", run: 1 }),
    animationFile({ scheme: "light", run: 2 }),
  );
});

test("a run's number is new in this page, and after it loads again", async () => {
  const now = 1_800_000_000_000;
  const first = nextRun(now);
  assert.equal(first, now);
  // Twice in one millisecond, and after the clock was set back.
  const second = nextRun(now);
  const third = nextRun(now - 60_000);
  assert.ok(second > first && third > second);

  // The next load of the page starts to count again, at a later time.
  const loadedAgain = await import("./logo.ts?again");
  assert.ok(![first, second, third].includes(loadedAgain.nextRun(now + 500)));

  const before = Date.now();
  assert.ok((await import("./logo.ts?clock")).nextRun() >= before);
});

test("another theme shows the still logo, not a second run", () => {
  const played = { scheme: "dark", run: 1 };
  assert.equal(shownRun("dark", played), played);
  assert.equal(shownRun("light", played), undefined);
  assert.equal(shownRun("light", undefined), undefined);
});

test("the home screen's icons are there", () => {
  const { icons } = JSON.parse(
    readFileSync(inPublic("/manifest.json"), "utf8"),
  );
  assert.ok(icons.length);
  for (const { src } of icons) assert.ok(existsSync(inPublic(src)), src);
});
