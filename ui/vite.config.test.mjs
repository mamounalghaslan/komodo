// What the build's config has to hold to.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { loadConfigFromFile } from "vite";

const dir = import.meta.dirname;
const packageJson = JSON.parse(
  readFileSync(path.join(dir, "package.json"), "utf8"),
);

/** vite.config.ts as `vite build --mode <mode>` loads it. */
const load = (mode) =>
  loadConfigFromFile(
    { command: "build", mode },
    path.join(dir, "vite.config.ts"),
    dir,
    "silent",
  );

// The build puts plain text where mogh_ui loads Monaco: if mogh_ui moved
// that import, the build would stop (vite.config.ts), and this says why.
test("mogh_ui loads its editor where plain text takes its place", () => {
  const monaco = path.join(dir, "node_modules/mogh_ui/dist/components/monaco");
  assert.ok(existsSync(path.join(monaco, "editor.js")));
  const index = readFileSync(path.join(monaco, "index.js"), "utf8");
  assert.match(index, /import\("\.\/editor"\)/);
  // By the names it takes from there, which plain-editors.tsx exports.
  const ours = readFileSync(
    path.join(dir, "src/components/plain-editors.tsx"),
    "utf8",
  );
  for (const name of ["MonacoEditorImpl", "MonacoDiffEditorImpl"]) {
    assert.match(index, new RegExp(`default: m\\.${name}\\b`), name);
    assert.match(ours, new RegExp(`export function ${name}\\b`), name);
  }
});

// mogh_ui and komodo_client may be linked (`file:`):
// their imports then resolve from their own node_modules, unless the
// package is deduped. Two copies of react / Mantine / react-query break
// the hooks and contexts, two of mogh_auth_client split the store of
// the current login.
test("every package the app shares with a linked package is deduped", async () => {
  const { config } = await load("production");
  const dedupe = new Set(config.resolve.dedupe);
  const appPackages = new Set([
    ...Object.keys(packageJson.dependencies ?? {}),
    ...Object.keys(packageJson.devDependencies ?? {}),
  ]);
  const missing = [];
  for (const linked of ["mogh_ui", "mogh_auth_client", "komodo_client"]) {
    const manifest = JSON.parse(
      readFileSync(
        path.join(dir, "node_modules", linked, "package.json"),
        "utf8",
      ),
    );
    const shared = [
      ...Object.keys(manifest.dependencies ?? {}),
      ...Object.keys(manifest.peerDependencies ?? {}).filter(
        // sass / sass-embedded: optional peers the build itself runs
        // (scss), never bundled.
        (name) => !manifest.peerDependenciesMeta?.[name]?.optional,
      ),
    ].filter((name) => appPackages.has(name));
    for (const name of shared) {
      if (!dedupe.has(name)) missing.push(`${name} (of ${linked})`);
    }
  }
  assert.deepEqual(missing, []);
});
