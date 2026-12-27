import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { createHighlighter, type BundledLanguage } from 'shiki'
import type { Plugin } from 'vite'
import { defineConfig, type HeadConfig } from 'vitepress'

const siteImporter = fileURLToPath(new URL('../index.md', import.meta.url))
const docsDir = fileURLToPath(new URL('../../docs/', import.meta.url))
const changelogFile = fileURLToPath(new URL('../../CHANGELOG.md', import.meta.url))

// The site's sources are this directory (landing page, guide) plus the
// repository's `docs/` (configuration, templates, languages), served
// as they are so they are never copied. The source directory is therefore
// the repository root, with everything but `site/` and `docs/` excluded.
//
// GitHub Pages serves it (.github/workflows/site.yml). SITE_BASE is the
// base path: `/` on the custom domain, `/geirs/` on geirs-dev.github.io.
const changelog = readFileSync(new URL('../../CHANGELOG.md', import.meta.url), 'utf8')
const version = /^## \[(\d+\.\d+\.\d+[^\]]*)\]/m.exec(changelog)?.[1] ?? ''
const playgroundDir = fileURLToPath(new URL('../playground/data/', import.meta.url))

// The playground's data (crates/geirs/tests/playground.rs writes it) is
// highlighted here, at build time, so the page ships HTML and no highlighter.
// `virtual:playground` exports the index and one lazy loader per target;
// each target is its own chunk.
function playground(): Plugin {
  const id = 'virtual:playground'
  const langs: Record<string, BundledLanguage> = {
    rs: 'rust', py: 'python', pyi: 'python', go: 'go', mod: 'go', ts: 'typescript', js: 'javascript',
    swift: 'swift', kt: 'kotlin', kts: 'kotlin', java: 'java', toml: 'toml', json: 'json', xml: 'xml',
    yaml: 'yaml', yml: 'yaml', md: 'markdown',
  }
  const langOf = (path: string) => {
    const name = path.split('/').pop() ?? ''
    if (name === 'go.mod') return 'go'
    return langs[name.split('.').pop() ?? ''] ?? 'text'
  }
  const highlighter = createHighlighter({
    themes: ['github-light', 'github-dark'],
    langs: [...new Set(Object.values(langs))],
  })
  const html = async (path: string, content: string) =>
    (await highlighter).codeToHtml(content, {
      lang: langOf(path),
      themes: { light: 'github-light', dark: 'github-dark' },
      defaultColor: false,
    })
  const read = (name: string) => JSON.parse(readFileSync(`${playgroundDir}${name}.json`, 'utf8'))
  return {
    name: 'geirs:playground',
    resolveId(source) {
      return source === id || source.startsWith(`${id}/`) ? `\0${source}` : null
    },
    async load(resolved) {
      if (resolved === `\0${id}`) {
        const index = read('index')
        const targets = readdirSync(playgroundDir)
          .filter((f) => f.endsWith('.json') && f !== 'index.json')
          .map((f) => f.slice(0, -'.json'.length))
          .sort()
        for (const t of targets) this.addWatchFile(`${playgroundDir}${t}.json`)
        this.addWatchFile(`${playgroundDir}index.json`)
        const spec = { path: index.spec.path, html: await html(index.spec.path, index.spec.content) }
        const loaders = targets.map((t) => `${JSON.stringify(t)}: () => import(${JSON.stringify(`${id}/${t}`)})`)
        return [
          `export const generator = ${JSON.stringify(index.generator)}`,
          `export const spec = ${JSON.stringify(spec)}`,
          `export const languages = ${JSON.stringify(index.languages)}`,
          `export const targets = {${loaders.join(',')}}`,
        ].join('\n')
      }
      if (resolved.startsWith(`\0${id}/`)) {
        const name = resolved.slice(`\0${id}/`.length)
        const files = await Promise.all(
          (read(name).files as { path: string; content: string }[]).map(async (f) => ({
            path: f.path,
            lines: f.content.split('\n').length,
            html: await html(f.path, f.content),
          })),
        )
        return `export default ${JSON.stringify(files)}`
      }
      return null
    },
  }
}

const base = process.env.SITE_BASE ?? '/'
const repo = 'https://github.com/geirs-dev/geirs'
const origin = 'https://geirshq.dev'

// GitHub shows frontmatter as a table, so the repository's own files carry none.
const descriptions: Record<string, string> = {
  'changelog.md': 'What changed in each version of geirs, the OpenAPI client generator, newest first.',
  'docs/config.md':
    'Reference for every geirs.toml key, with its type and default: the spec, filters, renames, targets and plugin options.',
  'docs/languages.md':
    'The languages, model backends and transports geirs generates API clients for, and the OpenAPI features each one supports.',
  'docs/templates.md':
    'Customize the code geirs generates: eject the default minijinja templates of a language and override the ones you need.',
}

// Google reads the site name from WebSite, on the home page only.
const structuredData = {
  '@context': 'https://schema.org',
  '@graph': [
    { '@type': 'WebSite', name: 'geirs', url: `${origin}/` },
    {
      '@type': 'SoftwareApplication',
      name: 'geirs',
      url: `${origin}/`,
      description: 'Generates typed models and API clients from OpenAPI 3.0 and 3.1 specs.',
      applicationCategory: 'DeveloperApplication',
      operatingSystem: 'macOS, Linux, Windows',
      softwareVersion: version,
      license: ['https://spdx.org/licenses/MIT', 'https://spdx.org/licenses/Apache-2.0'],
      offers: { '@type': 'Offer', price: 0, priceCurrency: 'USD' },
      sameAs: [repo, 'https://crates.io/crates/geirs'],
    },
  ],
}

export default defineConfig({
  title: 'geirs',
  titleTemplate: ':title | geirs OpenAPI generator',
  description:
    'OpenAPI 3.0/3.1 client generator: typed models and API clients for Rust, Python, Go, TypeScript, Swift, Kotlin and Java.',
  lang: 'en-US',
  base,
  srcDir: '..',
  srcExclude: [
    '**/node_modules/**',
    'target/**',
    'crates/**',
    'fixtures/**',
    'conformance/**',
    'plugins/**',
    '.github/**',
    'docs/ir.md',
    'docs/writing-a-plugin.md',
    'docs/conformance.md',
    'adr/**',
    // Repository files, not pages (CHANGELOG.md is one: it is the changelog).
    'README.md',
    'site/README.md',
    'AGENTS.md',
    'CONTEXT.md',
    'CONTRIBUTING.md',
    'CODE_OF_CONDUCT.md',
    'SECURITY.md',
    'SUPPORT.md',
  ],
  rewrites: {
    'site/index.md': 'index.md',
    'CHANGELOG.md': 'changelog.md',
    'docs/support-matrix.md': 'docs/languages.md',
    'site/guide/:page': 'guide/:page',
    'site/extensions/:page': 'extensions/:page',
    'site/playground.md': 'playground.md',
  },
  cleanUrls: true,
  sitemap: { hostname: origin },
  vite: {
    publicDir: 'site/public',
    plugins: [
      playground(),
      {
        // Pages under ../docs, and the changelog, live outside this package, so bare imports
        // that VitePress compiles into them (`vue`, …) would not find
        // site/node_modules. Resolve them as if imported from a page here.
        name: 'geirs:resolve-from-site',
        enforce: 'pre',
        async resolveId(id, importer, options) {
          if (!(importer?.startsWith(docsDir) || importer === changelogFile) || id.startsWith('.') || id.startsWith('/') || id.includes('\0')) {
            return null
          }
          return this.resolve(id, siteImporter, { ...options, skipSelf: true })
        },
      },
    ],
  },
  // The sitemap's <lastmod> comes from git, so the deploy checks out the full history.
  lastUpdated: true,
  transformPageData(pageData) {
    const { relativePath, frontmatter } = pageData
    if (relativePath === 'changelog.md') frontmatter.layout = 'changelog'
    const path = relativePath.replace(/(^|\/)index\.md$/, '$1').replace(/\.md$/, '')
    frontmatter.head = [...(frontmatter.head ?? []), ['link', { rel: 'canonical', href: `${origin}/${path}` }]]
    if (descriptions[relativePath]) pageData.description = descriptions[relativePath]
  },
  transformHead({ page, title, description, pageData }) {
    if (page === '404.md') return [['meta', { name: 'robots', content: 'noindex' }]]
    const canonical = pageData.frontmatter.head.find(([tag, attrs]: [string, Record<string, string>]) => tag === 'link' && attrs.rel === 'canonical')
    const image = `${origin}/social-card.png`
    const og: Record<string, string> = {
      'og:type': 'website',
      'og:site_name': 'geirs',
      'og:title': title,
      'og:description': description,
      'og:url': canonical[1].href,
      'og:image': image,
      'og:image:width': '1200',
      'og:image:height': '630',
      'og:image:alt': 'geirs: OpenAPI to typed clients',
    }
    return [
      ...Object.entries(og).map(([property, content]): HeadConfig => ['meta', { property, content }]),
      ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
      ...(page === 'index.md'
        ? [['script', { type: 'application/ld+json' }, JSON.stringify(structuredData)] satisfies HeadConfig]
        : []),
    ]
  },
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}favicon.svg` }],
    ['meta', { name: 'theme-color', content: '#0c0c0e' }],
  ],
  markdown: {
    headers: { level: [2, 3] },
    theme: { light: 'github-light', dark: 'github-dark' },
    config(md) {
      // The repository's docs/ are written for GitHub, where a stray
      // `<Module>` in a table is just text; Vue would read it as an
      // unclosed tag. Render raw HTML in docs/ pages as text (comments and
      // `<br>`, which the generated tables use, excepted); the site's own
      // pages keep their HTML.
      md.core.ruler.after('inline', 'geirs-docs-html-as-text', (state) => {
        const path: string = state.env?.relativePath ?? ''
        if (!path.startsWith('docs/')) return
        const isComment = (s: string) => s.trimStart().startsWith('<!--')
        const isBreak = (s: string) => /^<br\s*\/?>$/i.test(s.trim())
        for (const token of state.tokens) {
          if (token.type === 'html_block' && !isComment(token.content)) {
            token.type = 'paragraph_open'
            token.tag = 'p'
            const text = new state.Token('text', '', 0)
            text.content = token.content.trim()
            token.children = [text]
          }
          for (const child of token.children ?? []) {
            if (child.type === 'html_inline' && !isComment(child.content) && !isBreak(child.content)) {
              child.type = 'text'
            }
          }
        }
      })
    },
  },
  themeConfig: {
    siteTitle: 'geirs',
    version,
    logo: '/logo.svg',
    nav: [
      { text: 'Guide', link: '/guide/getting-started', activeMatch: '/guide/' },
      { text: 'Reference', link: '/docs/config', activeMatch: '^/docs/config' },
      { text: 'Playground', link: '/playground' },
    ],
    sidebar: [
      {
        text: 'Guide',
        items: [
          { text: 'Getting started', link: '/guide/getting-started' },
          { text: 'Configuration', link: '/guide/configuration' },
          { text: 'Commands', link: '/guide/commands' },
          { text: 'Coding agents', link: '/guide/agents' },
        ],
      },
      {
        text: 'Languages',
        items: [
          { text: 'Overview', link: '/docs/languages' },
          { text: 'TypeScript', link: '/guide/typescript' },
          { text: 'Python', link: '/guide/python' },
          { text: 'Go', link: '/guide/go' },
          { text: 'Swift', link: '/guide/swift' },
          { text: 'Kotlin', link: '/guide/kotlin' },
          { text: 'Java', link: '/guide/java' },
          { text: 'Rust', link: '/guide/rust' },
        ],
      },
      {
        text: 'Advanced',
        items: [
          { text: 'Streaming', link: '/guide/streaming' },
          { text: 'Templates', link: '/docs/templates' },
        ],
      },
      {
        text: 'Reference',
        items: [
          { text: 'geirs.toml', link: '/docs/config' },
        ],
      },
      {
        text: 'Extensions',
        items: [
          { text: 'Overview', link: '/extensions/' },
          { text: 'TanStack Query', link: '/extensions/tanstack-query' },
          { text: 'Pinia Colada', link: '/extensions/pinia-colada' },
        ],
      },
    ],
    socialLinks: [{ icon: 'github', link: repo }],
    search: { provider: 'local' },
    outline: { level: [2, 3] },
    editLink: {
      pattern: `${repo}/edit/main/:path`,
      text: 'Edit this page',
    },
    footer: {
      message: 'MIT OR Apache-2.0',
    },
  },
})
