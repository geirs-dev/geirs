<script setup lang="ts">
import { computed } from 'vue'
import { useData, useRoute, withBase } from 'vitepress'
import type { DefaultTheme } from 'vitepress'
import Shell from './Shell.vue'

type Group = { text?: string; items?: { text: string; link: string }[] }

const { theme, page, frontmatter } = useData()
const route = useRoute()

const groups = computed(() => (Array.isArray(theme.value.sidebar) ? (theme.value.sidebar as Group[]) : []))
const hasSidebar = computed(() => frontmatter.value.sidebar !== false && groups.value.length > 0)

const clean = (p: string) => p.replace(/(\.html|\/)$/, '').replace(/\/index$/, '') || '/'
const isActive = (link: string) => clean(route.path) === clean(withBase(link))

const outline = computed(() =>
  (page.value.headers ?? []).flatMap((h) => [h, ...(h.children ?? [])]).filter((h) => h.level <= 3),
)
const edit = computed(() => {
  const e = theme.value.editLink as DefaultTheme.EditLink | undefined
  return e ? { href: e.pattern.replace(':path', page.value.relativePath), text: e.text ?? 'Edit this page' } : null
})
</script>

<template>
  <Shell>
    <div class="docs" :class="{ 'no-sidebar': !hasSidebar, 'no-toc': !outline.length }">
      <nav v-if="hasSidebar" class="side" aria-label="Documentation">
        <div v-for="g in groups" :key="g.text" class="side-group">
          <div class="side-heading">{{ g.text }}</div>
          <a
            v-for="i in g.items"
            :key="i.link"
            :href="withBase(i.link)"
            :class="{ active: isActive(i.link) }"
            :aria-current="isActive(i.link) ? 'page' : undefined"
            >{{ i.text }}</a
          >
        </div>
      </nav>
      <article class="doc">
        <Content class="vp-doc" />
        <a v-if="edit" class="edit" :href="edit.href" target="_blank" rel="noreferrer">{{ edit.text }}</a>
      </article>
      <nav v-if="outline.length" class="toc" aria-label="On this page">
        <div class="side-heading">On this page</div>
        <a v-for="h in outline" :key="h.link" :href="h.link" :class="'l' + h.level">{{ h.title }}</a>
      </nav>
    </div>
  </Shell>
</template>

<style scoped>
.docs {
  display: grid;
  grid-template-columns: 200px minmax(0, 1fr) 180px;
  gap: 48px;
  align-items: start;
}

.docs.no-sidebar {
  grid-template-columns: minmax(0, 1fr) 180px;
}

.docs.no-toc {
  grid-template-columns: 200px minmax(0, 1fr);
}

.docs.no-sidebar.no-toc {
  grid-template-columns: minmax(0, 1fr);
}

.side,
.toc {
  position: sticky;
  top: 24px;
  display: flex;
  flex-direction: column;
  gap: 6px;
  max-height: calc(100vh - 48px);
  overflow-y: auto;
  font-size: 14px;
}

.side-group {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 24px;
}

.side-heading {
  margin-bottom: 4px;
  font-family: var(--g-mono);
  font-size: 12px;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--g-muted);
}

.side a,
.toc a {
  color: var(--g-text-2);
  text-decoration: none;
}

.side a:hover,
.toc a:hover {
  color: var(--g-text);
}

.side a.active {
  color: var(--g-text);
  font-weight: 600;
}

.toc a {
  font-size: 13px;
}

.toc a.l3 {
  padding-left: 12px;
}

.doc {
  min-width: 0;
  padding-bottom: 72px;
}

.doc :deep(.vp-doc > :first-child) {
  margin-top: 0;
}

.edit {
  display: inline-block;
  margin-top: 32px;
  font-family: var(--g-mono);
  font-size: 12px;
  color: var(--g-muted);
}

@media (max-width: 1100px) {
  .docs,
  .docs.no-sidebar {
    grid-template-columns: 200px minmax(0, 1fr);
  }

  .docs.no-sidebar {
    grid-template-columns: minmax(0, 1fr);
  }

  .toc {
    display: none;
  }
}

@media (max-width: 860px) {
  .docs,
  .docs.no-sidebar,
  .docs.no-toc {
    grid-template-columns: minmax(0, 1fr);
  }

  .side {
    display: none;
  }
}
</style>
