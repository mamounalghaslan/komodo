# Docs site

The documentation, built with [Docusaurus](https://docusaurus.io/). Needs Node 26 or later. The pages are in `docs`.

```sh
npm ci
npm start        # shows changes right away
npm run build    # writes the site to build/, and fails on a broken link
```

`build/` holds only static files: any web server can serve it. To serve it from a subfolder,
build with `DOCSITE_BASE_URL=/that/folder/`.
