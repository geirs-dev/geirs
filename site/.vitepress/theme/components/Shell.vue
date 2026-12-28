<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useData, useRoute, withBase } from 'vitepress'
import { VPNavBarSearch } from 'vitepress/theme'

defineProps<{ wide?: boolean }>()

const { isDark, theme } = useData()
const version = computed(() => (theme.value.version as string | undefined) ?? '')
const repo = 'https://github.com/geirs-dev/geirs'

type Link = { text: string; link: string; note?: string }
type Menu = { text: string; link?: string; items?: Link[] }

const menus: Menu[] = [
  {
    text: 'Docs',
    link: '/guide/getting-started',
    items: [
      { text: 'Get started', link: '/guide/getting-started', note: 'install, generate, configure' },
      { text: 'Configuration', link: '/guide/configuration', note: 'geirs.toml and language options' },
      { text: 'Commands', link: '/guide/commands', note: 'every subcommand and exit code' },
      { text: 'Languages', link: '/docs/languages', note: 'models, transports, supported constructs' },
    ],
  },
  { text: 'Playground', link: '/playground' },
  { text: 'Issues', link: `${repo}/issues` },
]

const groups = computed(() => (theme.value.sidebar ?? []) as { text: string; items: Link[] }[])
const guides = computed(() =>
  (groups.value.find((g) => g.text === 'Languages')?.items ?? []).filter((item) => item.link.startsWith('/guide/')),
)

const footer = computed<{ heading: string; items: Link[] }[]>(() => [
  { heading: 'Docs', items: menus[0].items ?? [] },
  { heading: 'Language guides', items: guides.value },
  {
    heading: 'Source',
    items: [
      { text: 'GitHub', link: repo },
      { text: 'Issues', link: `${repo}/issues` },
      { text: 'License', link: `${repo}/blob/main/README.md#license` },
    ],
  },
  {
    heading: 'Legal',
    items: [
      { text: 'Privacy', link: '/privacy' },
      { text: 'Terms', link: '/terms' },
    ],
  },
])

const isExternal = (link: string) => link.startsWith('http')
const href = (link: string) => (isExternal(link) ? link : withBase(link))
const target = (link: string) => (isExternal(link) ? '_blank' : undefined)

const route = useRoute()
const clean = (p: string) => p.replace(/(\.html|\/)$/, '')
const current = (link: string) => (!isExternal(link) && clean(route.path) === clean(withBase(link)) ? 'page' : undefined)

const mounted = ref(false)
const main = ref<HTMLElement>()
function skip() {
  main.value?.focus()
  main.value?.scrollIntoView()
}

const menuOpen = ref(false)
const burger = ref<HTMLButtonElement>()
watch(() => route.path, () => (menuOpen.value = false))

// The dropdown opens on hover and focus, so Escape has to hide it without moving either.
const dropdowns = ref<HTMLElement[]>([])
const dismissed = ref(false)
function onEscape(e: KeyboardEvent) {
  if (e.key !== 'Escape') return
  if (menuOpen.value) {
    menuOpen.value = false
    burger.value?.focus()
  }
  for (const d of dropdowns.value) {
    const focused = d.contains(document.activeElement)
    if (!focused && !d.matches(':hover')) continue
    if (focused) d.querySelector('a')?.focus()
    dismissed.value = true
  }
}
function leave(e: FocusEvent) {
  if (!(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node | null)) dismissed.value = false
}

const announcement = ref('')
// VitePress's global copy handler only marks the button `.copied`.
function announceCopy(e: MouseEvent) {
  const button = (e.target as HTMLElement).closest('button.copy')
  if (!button) return
  announcement.value = ''
  setTimeout(() => (announcement.value = button.classList.contains('copied') ? 'Copied' : ''), 150)
}

onMounted(() => {
  mounted.value = true
  window.addEventListener('keydown', onEscape)
})
onBeforeUnmount(() => window.removeEventListener('keydown', onEscape))
</script>

<template>
  <div class="landing" @click="announceCopy">
    <a class="skip" href="#content" @click.prevent="skip">Skip to content</a>
    <div class="sr-only" role="status">{{ announcement }}</div>
    <div class="frame" :class="{ wide }">
      <header class="site-header">
        <div class="left">
          <a class="wordmark" :href="withBase('/')" aria-label="geirs home">
            <svg class="mark" viewBox="0 0 256 256" width="24" height="24" aria-hidden="true">
              <path fill="currentColor" fill-rule="evenodd" d="M128 16L240 128L128 240L16 128ZM128 50L92 122L128 200L164 122Z" />
            </svg>
            <span>geirs</span>
          </a>
          <nav class="menu" aria-label="Main">
            <template v-for="m in menus" :key="m.text">
              <div
                v-if="m.items"
                ref="dropdowns"
                class="dropdown"
                :class="{ dismissed }"
                @mouseleave="dismissed = false"
                @focusout="leave"
              >
                <a class="menu-link" :href="href(m.link!)">
                  {{ m.text }}
                  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                    <path fill="currentColor" d="M3.47 5.97a.75.75 0 0 1 1.06 0L8 9.44l3.47-3.47a.75.75 0 1 1 1.06 1.06l-4 4a.75.75 0 0 1-1.06 0l-4-4a.75.75 0 0 1 0-1.06Z" />
                  </svg>
                </a>
                <div class="panel">
                  <a v-for="item in m.items" :key="item.link" :href="href(item.link)" :aria-current="current(item.link)">
                    <span class="panel-title">{{ item.text }}</span>
                    <span class="panel-note">{{ item.note }}</span>
                  </a>
                </div>
              </div>
              <a
                v-else
                class="menu-link"
                :href="href(m.link!)"
                :target="target(m.link!)"
                :aria-current="current(m.link!)"
                rel="noreferrer"
              >
                {{ m.text }}<span v-if="isExternal(m.link!)" class="ext" aria-hidden="true">↗</span>
              </a>
            </template>
          </nav>
        </div>
        <div class="icons">
          <a v-if="version" class="version" :href="withBase('/changelog')" :title="`Changelog for v${version}`">v{{ version }}</a>
          <div class="search"><VPNavBarSearch /></div>
          <button
            type="button"
            class="icon"
            aria-label="Dark theme"
            :aria-pressed="mounted && isDark"
            @click="isDark = !isDark"
          >
            <svg class="when-light" viewBox="0 0 16 16" width="18" height="18" aria-hidden="true">
              <path fill="currentColor" d="M9.598 1.591a.749.749 0 0 1 .785-.175 7.001 7.001 0 1 1-8.967 8.967.75.75 0 0 1 .961-.96 5.5 5.5 0 0 0 7.046-7.046.75.75 0 0 1 .175-.786Zm1.616 1.945a7 7 0 0 1-7.678 7.678 5.499 5.499 0 1 0 7.678-7.678Z" />
            </svg>
            <svg class="when-dark" viewBox="0 0 16 16" width="18" height="18" aria-hidden="true">
              <path fill="currentColor" d="M8 12a4 4 0 1 1 0-8 4 4 0 0 1 0 8Zm0-1.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Zm5.657-8.157a.75.75 0 0 1 0 1.061l-1.061 1.06a.749.749 0 0 1-1.275-.326.749.749 0 0 1 .215-.734l1.06-1.06a.75.75 0 0 1 1.06 0Zm-9.193 9.193a.75.75 0 0 1 0 1.06l-1.06 1.061a.75.75 0 1 1-1.061-1.06l1.06-1.061a.75.75 0 0 1 1.061 0ZM8 0a.75.75 0 0 1 .75.75v1.5a.75.75 0 0 1-1.5 0V.75A.75.75 0 0 1 8 0ZM3 8a.75.75 0 0 1-.75.75H.75a.75.75 0 0 1 0-1.5h1.5A.75.75 0 0 1 3 8Zm13 0a.75.75 0 0 1-.75.75h-1.5a.75.75 0 0 1 0-1.5h1.5A.75.75 0 0 1 16 8Zm-8 5a.75.75 0 0 1 .75.75v1.5a.75.75 0 0 1-1.5 0v-1.5A.75.75 0 0 1 8 13Zm3.536-1.464a.75.75 0 0 1 1.06 0l1.061 1.06a.75.75 0 0 1-1.06 1.061l-1.061-1.06a.75.75 0 0 1 0-1.061ZM2.343 2.343a.75.75 0 0 1 1.061 0l1.06 1.061a.751.751 0 0 1-.018 1.042.751.751 0 0 1-1.042.018l-1.06-1.06a.75.75 0 0 1 0-1.06Z" />
            </svg>
          </button>
          <a class="icon" :href="repo" target="_blank" rel="noreferrer" aria-label="GitHub (opens in a new tab)">
            <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true">
              <path fill="currentColor" d="M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8c0-4.42 3.58-8 8-8Z" />
            </svg>
          </a>
          <button
            ref="burger"
            type="button"
            class="icon burger"
            aria-controls="mobile-menu"
            :aria-expanded="menuOpen"
            aria-label="Menu"
            @click="menuOpen = !menuOpen"
          >
            <span :class="{ open: menuOpen }" />
          </button>
        </div>
      </header>

      <!-- Mobile menu: it carries the whole sidebar, which narrow pages hide. -->
      <nav v-show="menuOpen" id="mobile-menu" class="mobile-menu" aria-label="Main">
        <template v-for="g in groups" :key="g.text">
          <div class="mobile-heading">{{ g.text }}</div>
          <a
            v-for="item in g.items"
            :key="item.link"
            :href="href(item.link)"
            :aria-current="current(item.link)"
            @click="menuOpen = false"
            >{{ item.text }}</a
          >
        </template>
        <div class="mobile-heading">More</div>
        <template v-for="m in menus.filter((x) => !x.items)" :key="m.text">
          <a :href="href(m.link!)" :target="target(m.link!)" :aria-current="current(m.link!)" rel="noreferrer"
            >{{ m.text }}<span v-if="isExternal(m.link!)" aria-hidden="true"> ↗</span></a
          >
        </template>
      </nav>

      <main id="content" ref="main" class="main" :class="{ wide }" tabindex="-1">
        <slot />
      </main>
    </div>

    <footer class="site-footer">
      <div class="footer-frame">
        <div class="footer-cols">
          <div class="footer-brand">
            <span class="footer-word">geirs</span>
            <p>OpenAPI to typed clients</p>
          </div>
          <div v-for="col in footer" :key="col.heading" class="footer-col">
            <div class="footer-heading">{{ col.heading }}</div>
            <div v-for="(item, i) in col.items" :key="item.link" class="tree-row">
              <span class="tree-branch" aria-hidden="true">{{ i === col.items.length - 1 ? '└──' : '├──' }}</span>
              <a :href="href(item.link)" :target="target(item.link)" rel="noreferrer">{{ item.text }}</a>
            </div>
          </div>
        </div>
        <div class="footer-bottom">geirs · MIT OR Apache-2.0</div>
      </div>
    </footer>
  </div>
</template>

<style scoped>
.landing {
  min-height: 100vh;
  /* The marks on the frame's rules stick out of a window narrower than the frame. */
  overflow-x: clip;
  background: var(--g-bg);
  color: var(--g-text);
  font-family: var(--g-sans);
}

/* The frame: a centered column with hairline side rules. */
.frame {
  max-width: var(--g-frame);
  margin: 0 auto;
  border-right: 1px solid var(--g-rule);
  border-left: 1px solid var(--g-rule);
}

.frame.wide {
  max-width: none;
  border: 0;
}

.frame.wide .site-header,
.frame.wide .mobile-menu {
  max-width: var(--g-frame);
  margin: 0 auto;
  border-right: 1px solid var(--g-rule);
  border-left: 1px solid var(--g-rule);
}

/* The rule under the header spans the window, past the framed header. */
.site-header::after {
  content: '';
  position: absolute;
  right: 0;
  bottom: 0;
  left: 0;
  height: 1px;
  background: var(--g-rule);
  box-shadow: 0 0 0 100vmax var(--g-rule);
  clip-path: inset(0 -100vmax);
}

.site-header {
  position: relative;
  z-index: 20;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 24px;
}

.left {
  display: flex;
  align-items: center;
  gap: 40px;
}

.wordmark {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: 20px;
  font-weight: 700;
  letter-spacing: -0.02em;
  color: var(--g-text);
  text-decoration: none;
}

.mark {
  display: block;
  color: var(--g-text);
}

.version {
  padding: 2px 8px;
  font-family: var(--g-mono);
  font-size: 12px;
  color: var(--g-muted);
  text-decoration: none;
  border: 1px solid var(--g-border);
  border-radius: 2px;
}

.version:hover {
  color: var(--g-text);
  border-color: var(--g-text);
}

.menu {
  display: flex;
  align-items: center;
  gap: 32px;
}

.menu-link {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-family: var(--g-sans);
  font-size: 16px;
  color: var(--g-text);
  text-decoration: none;
}

.menu-link:hover {
  color: var(--g-muted);
}

.ext {
  font-size: 13px;
}

.dropdown {
  position: relative;
}

.panel {
  position: absolute;
  z-index: 1;
  top: 100%;
  left: -16px;
  display: none;
  min-width: 300px;
  margin-top: 12px;
  padding: 8px;
  background: var(--g-bg);
  border: 1px solid var(--g-rule);
  border-radius: 6px;
  box-shadow: 0 12px 32px rgba(0, 0, 0, 0.08);
}

/* Keep the panel open while the pointer crosses the gap. */
.panel::before {
  content: '';
  position: absolute;
  inset: -14px 0 auto;
  height: 14px;
}

.dropdown:hover .panel,
.dropdown:focus-within .panel {
  display: block;
}

.dropdown.dismissed .panel {
  display: none;
}

.panel a {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 10px 12px;
  text-decoration: none;
  border-radius: 4px;
}

.panel a:hover {
  background: var(--g-surface);
}

.panel-title {
  font-size: 14px;
  color: var(--g-text);
}

.panel-note {
  font-family: var(--g-mono);
  font-size: 11px;
  color: var(--g-muted);
}

.icons {
  display: flex;
  align-items: center;
  gap: 10px;
}

.icon {
  display: grid;
  place-items: center;
  min-width: 24px;
  min-height: 24px;
  color: var(--g-muted);
}

.icon:hover {
  color: var(--g-text);
}

/* The site search, reduced to an icon like the others (VitePress 2 class
 * names). */
.search :deep(.VPNavBarSearch) {
  padding: 0;
}

.search :deep(.VPNavBarSearchButton) {
  display: grid;
  place-items: center;
  margin: 0;
  padding: 0;
  width: 24px;
  height: 24px;
  background: transparent;
  border: 0;
  color: var(--g-muted);
}

.search :deep(.VPNavBarSearchButton:hover) {
  color: var(--g-text);
}

.search :deep(.vpi-search) {
  width: 18px;
  height: 18px;
}

.search :deep(.VPNavBarSearchButton .text),
.search :deep(.VPNavBarSearchButton .keys) {
  display: none;
}

.burger {
  display: none;
  width: 24px;
  height: 24px;
}

.burger span,
.burger span::before {
  display: block;
  width: 22px;
  height: 2px;
  background: var(--g-text);
  transition: transform 150ms;
}

.burger span {
  position: relative;
  transform: translateY(-4px);
}

.burger span::before {
  content: '';
  position: absolute;
  top: 8px;
}

.burger span.open {
  transform: rotate(45deg);
}

.burger span.open::before {
  top: 0;
  transform: rotate(-90deg);
}

.mobile-menu {
  display: flex;
  flex-direction: column;
  padding: 8px 24px 24px;
  border-top: 1px solid var(--g-rule);
}

.mobile-menu a {
  padding: 10px 0;
  font-size: 17px;
  color: var(--g-text);
  text-decoration: none;
  border-bottom: 1px solid var(--g-rule);
}

.mobile-menu a[aria-current] {
  font-weight: 600;
}

.mobile-heading {
  margin-top: 16px;
  font-family: var(--g-mono);
  font-size: 11px;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: var(--g-muted);
}

.main {
  padding: 72px 48px 0;
}

.main:focus {
  outline: none;
}

.skip {
  position: absolute;
  z-index: 100;
  top: 8px;
  left: 8px;
  padding: 8px 12px;
  font-size: 14px;
  color: var(--g-bg);
  background: var(--g-text);
  border-radius: 2px;
}

.skip:not(:focus) {
  clip-path: inset(50%);
  width: 1px;
  height: 1px;
  padding: 0;
  overflow: hidden;
}

@media (min-width: 861px) {
  .mobile-menu {
    display: none !important;
  }
}

.main.wide {
  padding: 24px 24px 48px;
}

/* Footer: a dark band with link columns, in the frame's width. */
.site-footer {
  margin-top: 0;
  border-top: 1px solid var(--g-rule);
  background: var(--g-footer-bg);
  color: var(--g-footer-text);
}

.footer-frame {
  max-width: var(--g-frame);
  margin: 0 auto;
  padding: 64px 48px 0;
}

.footer-cols {
  display: grid;
  grid-template-columns: 2fr repeat(4, 1fr);
  gap: 32px;
}

.footer-word {
  font-size: 22px;
  font-weight: 700;
  letter-spacing: -0.02em;
}

.footer-brand p {
  margin: 8px 0 0;
  font-size: 14px;
  color: var(--g-footer-muted);
}

.footer-heading {
  margin-bottom: 16px;
  font-family: var(--g-mono);
  font-size: 11px;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: var(--g-footer-muted);
}

.tree-row {
  display: flex;
  gap: 8px;
  font-family: var(--g-mono);
  font-size: 13px;
  line-height: 2;
  white-space: nowrap;
}

.tree-branch {
  color: var(--g-footer-rule);
}

.tree-row a {
  color: var(--g-footer-text);
  text-decoration: none;
}

.tree-row a:hover {
  color: var(--g-footer-muted);
}

.footer-bottom {
  margin-top: 64px;
  padding: 24px 0;
  font-size: 12px;
  color: var(--g-footer-muted);
  border-top: 1px solid var(--g-footer-rule);
}

@media (max-width: 860px) {
  .frame,
  .frame.wide .site-header,
  .frame.wide .mobile-menu {
    border-right: 0;
    border-left: 0;
  }

  .site-header {
    padding: 16px;
  }

  .menu {
    display: none;
  }

  .burger {
    display: grid;
  }

  .mobile-menu {
    padding: 0 16px 16px;
  }

  .main {
    padding: 40px 16px 0;
  }

  .main.wide {
    padding: 16px 16px 32px;
  }

  .footer-frame {
    padding: 48px 16px 0;
  }

  .footer-cols {
    grid-template-columns: 1fr 1fr;
  }

  .footer-brand {
    grid-column: 1 / -1;
  }
}
</style>
