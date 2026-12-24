// Run with: `npm test` (in `ui/`).

import { test } from "node:test";
import assert from "node:assert/strict";
import { matchRoutes } from "react-router";
import { cleanupLink, containerLink, imageLink, volumeLink } from "./links.ts";

// The routes of the pages these paths lead to (router.tsx).
const ROUTES = [
  {
    path: "/:type",
    children: [
      { path: ":id/container/:container" },
      { path: ":id/image/:image" },
      { path: ":id/volume/:volume" },
    ],
  },
];

const paramsOf = (path) => matchRoutes(ROUTES, path)?.at(-1)?.params;

test("a container page by name, also with ? / # / %", () => {
  for (const name of ["my.db-1", "a?b", "a#b", "50% done", "a/b"]) {
    assert.deepEqual(paramsOf(containerLink("abc", name)), {
      type: "servers",
      id: "abc",
      container: name,
    });
  }
});

test("image and volume pages by name", () => {
  const image = "registry.example.com/team/app:1.0";
  assert.equal(paramsOf(imageLink("abc", image)).image, image);
  assert.equal(paramsOf(volumeLink("abc", "data")).volume, "data");
});

test("the cleanup of a server is found by its name", () => {
  const url = new URL(cleanupLink("a&b c"), "http://localhost");
  assert.equal(url.searchParams.get("server"), "a&b c");
});
