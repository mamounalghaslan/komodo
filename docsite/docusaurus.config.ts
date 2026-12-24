import { themes as prismThemes, type PrismTheme } from "prism-react-renderer";
import type { Config } from "@docusaurus/types";
import type * as Preset from "@docusaurus/preset-classic";

/** A Prism theme on another background color. */
const onBackground = (
  theme: PrismTheme,
  backgroundColor: string,
): PrismTheme => ({
  ...theme,
  plain: { ...theme.plain, backgroundColor },
});

const config: Config = {
  title: "Komodo",
  tagline: "One page for every GPU server",
  favicon: "img/favicon.ico",

  // Where the site is served, only for the links of its sitemap.
  url: process.env.DOCSITE_URL || "http://localhost:3000",
  baseUrl: process.env.DOCSITE_BASE_URL || "/",
  trailingSlash: false,

  onBrokenLinks: "throw",
  onBrokenAnchors: "throw",
  markdown: {
    hooks: {
      onBrokenMarkdownLinks: "throw",
      onBrokenMarkdownImages: "throw",
    },
  },

  presets: [
    [
      "classic",
      {
        docs: {
          // The site is only the docs: they start at its root.
          routeBasePath: "/",
          sidebarPath: "./sidebars.ts",
        },
        blog: false,
        theme: {
          customCss: "./src/css/custom.css",
        },
      } satisfies Preset.Options,
    ],
  ],

  themes: [
    [
      "@easyops-cn/docusaurus-search-local",
      {
        hashed: true,
        docsRouteBasePath: "/",
        indexBlog: false,
      },
    ],
  ],

  themeConfig: {
    colorMode: {
      respectPrefersColorScheme: true,
    },
    navbar: {
      hideOnScroll: true,
      logo: {
        alt: "Tegu",
        src: "img/logo-with-name.svg",
        srcDark: "img/logo-with-name-dark.svg",
      },
    },
    footer: {
      copyright:
        'A fork of <a href="https://github.com/moghtech/komodo">Komodo</a> by Mogh Technologies Inc. Licensed under GPL-3.0-or-later',
    },
    prism: {
      // Code blocks sit on the surface color of src/css/custom.css.
      theme: onBackground(prismThemes.oneLight, "#f1f2f3"),
      darkTheme: onBackground(prismThemes.oneDark, "#212328"),
      additionalLanguages: ["bash", "yaml", "toml", "nginx"],
    },
  } satisfies Preset.ThemeConfig,
};

export default config;
