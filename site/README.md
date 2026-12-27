# site

The geirs website, built with [VitePress](https://vitepress.dev): the
landing page (`index.md`), the user guide (`guide/`), and the user reference
in `docs/` (config, templates, support matrix). VitePress serves the `docs/`
pages as they are. It uses the repository root as its source directory and
excludes everything except `site/` and those pages. The internals docs (IR,
plugin guide, conformance, decisions) stay in the repository only.

```bash
npm ci
npm run dev       # http://localhost:5173/
npm run build     # .vitepress/dist
```

`.github/workflows/site.yml` builds it on every change to `site/` or
`docs/`, so a broken page fails the PR, and deploys it to GitHub Pages
(geirshq.dev) on every push to `main`. It checks out the full history,
because the sitemap's `<lastmod>` comes from git. `SITE_BASE` sets the base
path for a build served under a sub-path (`SITE_BASE=/geirs/`); the workflow
takes it from the Pages settings.

Every page renders inside `Shell.vue` (header with the latest released version,
linked to the changelog, and footer). The landing page uses `layout: landing`
(`Landing.vue`), the guide and reference use `DocsPage.vue`, and
`/changelog` is the repository's `CHANGELOG.md`, given `layout: changelog`
(`ChangelogPage.vue`, a list of releases to jump to) by `transformPageData`
in `config.mts`. The landing page also uses the `G*` components registered in
`.vitepress/theme/index.ts`.

`/playground` (`playground.md`, `layout: playground`, `Playground.vue`) shows
the real output of every target for `fixtures/specs/playground/openapi.yaml`.
Generation runs external formatters, so the output is precomputed into
`playground/data/` by `crates/geirs/tests/playground.rs`, which fails when it
is stale; regenerate it with
`GEIRS_UPDATE_PLAYGROUND=1 cargo test -p geirs --test playground`. The
`geirs:playground` plugin in `.vitepress/config.mts` highlights it with Shiki
at build time (`virtual:playground`, one lazy chunk per target).

`transformPageData` and `transformHead` in `config.mts` give every page its
canonical URL and share tags. `public/social-card.png` is a 1200x630
screenshot of `social/card.html`; take a new one after editing it.
