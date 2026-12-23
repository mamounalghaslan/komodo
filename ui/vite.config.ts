import path from "path";
import { defineConfig, loadEnv, Plugin, UserConfig } from "vite";
import react from "@vitejs/plugin-react";

const src = path.resolve(import.meta.dirname, "./src");

// mogh_ui loads Monaco (`./editor`) when an editor first shows. The only
// one left here is read only, the changes in a Save dialog, which plain
// text shows: our file takes that module's place, and Monaco (8 MB of
// the build, with its workers) stays out. An import of Monaco from
// anywhere else fails the build rather than bringing it back unseen.
const plainEditors = (): Plugin => ({
  name: "plain-editors",
  enforce: "pre",
  resolveId(source, importer) {
    if (
      source === "./editor" &&
      importer?.replaceAll("\\", "/").includes("/components/monaco/index.")
    ) {
      return path.join(src, "components/plain-editors.tsx");
    }
    if (/^(monaco-editor|monaco-yaml|@monaco-editor\/)/.test(source)) {
      this.error(`Monaco is not built: ${source}, imported by ${importer}`);
    }
  },
});

const CONFIG: UserConfig = {
  plugins: [plainEditors(), react()],
  resolve: {
    alias: [{ find: "@", replacement: src }],
    // One copy of each package shared with mogh_ui and komodo_client,
    // also while they are linked (npm link / file:), whose own
    // node_modules would otherwise be used for their imports
    // (vite.config.test.mjs checks the list against their manifests).
    // This matters most for mogh_auth_client: its `LOGIN_TOKENS` store
    // keeps this tab's current user in memory, so the app,
    // komodo_client and mogh_ui have to share the one instance.
    dedupe: [
      "@mantine/core",
      "@mantine/form",
      "@mantine/hooks",
      "@mantine/notifications",
      "@tanstack/react-table",
      "@tanstack/react-query",
      "lucide-react",
      "mogh_auth_client",
      "react",
      "react-dom",
      "react-router-dom",
    ],
  },
  optimizeDeps: {
    // mogh_ui ships ESM source for a bundler (`.module.scss`,
    // extensionless relative imports), which the dep optimizer can't
    // prebundle: Vite serves it as source.
    exclude: ["mogh_ui"],
    // @mantine/form and @tanstack/react-table are runtime-imported only via
    // the excluded mogh_ui — app src imports of react-table are
    // type-only, which the scanner erases — so they get served raw and their
    // nested CJS deps (fast-deep-equal, use-sync-external-store) break with
    // "does not provide an export named ...". Prebundling the packages
    // inlines those CJS deps with proper interop.
    include: ["@mantine/form", "@tanstack/react-table"],
  },
  build: {
    rolldownOptions: {
      output: {
        // Split stable vendor code out of the main chunk so app-code
        // changes don't invalidate the browser cache for react/mantine.
        codeSplitting: {
          groups: [
            {
              name: "react",
              test: /node_modules[\\/](react|react-dom|scheduler|react-router)[\\/]/,
            },
            {
              name: "mantine",
              test: /node_modules[\\/](@mantine|@floating-ui|react-transition-group|react-remove-scroll)[\\/]/,
            },
            {
              name: "tanstack",
              test: /node_modules[\\/]@tanstack[\\/]/,
            },
          ],
        },
      },
    },
  },
  css: {
    preprocessorOptions: {
      scss: {
        additionalData: '@use "mogh_ui/theme.scss" as theme;',
      },
    },
  },
};

// https://vitejs.dev/config/
export default defineConfig(({ mode }) => {
  // The env files of this mode only (`.env.development` for the dev
  // server), read without changing process.env. Vite puts every
  // VITE_* of process.env into the bundle, so loading
  // `.env.development` into process.env (as this config did) baked the
  // dev VITE_KOMODO_HOST into production builds: their users then sent
  // their logins and requests to that host.
  const env = loadEnv(mode, process.cwd(), "");
  return {
    ...CONFIG,
    server: {
      allowedHosts: env.ALLOWED_HOSTS?.split(","),
    },
  };
});
