<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import Shell from './Shell.vue'

type Version = { id: string; link: string; label: string; latest: boolean }

const versions = ref<Version[]>([])

// Release headings are read from the rendered page: the changelog's `##` lines.
function collect() {
  let seenRelease = false
  versions.value = Array.from(document.querySelectorAll<HTMLElement>('.changelog .vp-doc h2[id]')).map((h) => {
    // `0.2.0 - 2026-11-21`: the release date follows the version.
    const name = (h.textContent ?? '').replace(/[[\]\u200b]/g, '').trim().split(/\s+/)[0]
    const unreleased = /^unreleased$/i.test(name)
    const latest = !unreleased && !seenRelease
    if (!unreleased) seenRelease = true
    return { id: h.id, link: `#${h.id}`, label: unreleased ? 'Unreleased' : `v${name}`, latest }
  })
}

const active = ref('')

function track() {
  let current = versions.value[0]?.id ?? ''
  for (const v of versions.value) {
    const el = document.getElementById(v.id)
    if (el && el.getBoundingClientRect().top <= 120) current = v.id
  }
  active.value = current
}

function jump(link: string) {
  const el = document.getElementById(link.slice(1))
  if (!el) return
  history.replaceState(history.state, '', link)
  el.scrollIntoView({ block: 'start' })
}

// A link moves the reader, so focus follows; the select keeps it, or arrowing through it would break.
function follow(link: string) {
  jump(link)
  const el = document.getElementById(link.slice(1))
  if (!el) return
  el.tabIndex = -1
  el.focus({ preventScroll: true })
}

onMounted(async () => {
  await nextTick()
  collect()
  track()
  window.addEventListener('scroll', track, { passive: true })
})

onBeforeUnmount(() => window.removeEventListener('scroll', track))
</script>

<template>
  <Shell>
    <div class="changelog">
      <nav class="versions" aria-label="Versions">
        <div class="heading">Versions</div>
        <a
          v-for="v in versions"
          :key="v.id"
          :href="v.link"
          :class="{ active: v.id === active }"
          :aria-current="v.id === active ? 'location' : undefined"
          @click.prevent="follow(v.link)"
        >
          <span>{{ v.label }}</span>
          <span v-if="v.latest" class="tag">latest</span>
        </a>
      </nav>

      <label class="jump">
        <span class="heading">Jump to version</span>
        <select :value="'#' + active" @change="jump(($event.target as HTMLSelectElement).value)">
          <option v-for="v in versions" :key="v.id" :value="v.link">
            {{ v.label }}{{ v.latest ? ' (latest)' : '' }}
          </option>
        </select>
      </label>

      <article class="doc">
        <Content class="vp-doc" />
      </article>
    </div>
  </Shell>
</template>

<style scoped>
.changelog {
  display: grid;
  grid-template-columns: 200px minmax(0, 1fr);
  gap: 48px;
  align-items: start;
  padding-bottom: 72px;
}

.versions {
  position: sticky;
  top: 24px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: calc(100vh - 48px);
  overflow-y: auto;
}

.heading {
  margin-bottom: 8px;
  font-family: var(--g-mono);
  font-size: 12px;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--g-muted);
}

.versions a {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 10px;
  margin-left: -10px;
  font-family: var(--g-mono);
  font-size: 13px;
  color: var(--g-text-2);
  text-decoration: none;
  border-left: 2px solid transparent;
}

.versions a:hover {
  color: var(--g-text);
}

.versions a.active {
  color: var(--g-text);
  border-left-color: var(--g-text);
  background: var(--g-surface);
}

.tag {
  padding: 1px 6px;
  font-size: 10px;
  color: var(--g-muted);
  border: 1px solid var(--g-border);
  border-radius: 2px;
}

.jump {
  display: none;
}

.jump select {
  width: 100%;
  padding: 8px 10px;
  font-family: var(--g-mono);
  font-size: 13px;
  color: var(--g-text);
  background: var(--g-bg);
  border: 1px solid var(--g-border);
  border-radius: 2px;
}

.doc {
  min-width: 0;
}

.doc :deep(.vp-doc > :first-child) {
  margin-top: 0;
}

/* Each release starts a section the jump list can land on below the header. */
.doc :deep(.vp-doc h2) {
  scroll-margin-top: 24px;
}

@media (max-width: 860px) {
  .changelog {
    grid-template-columns: minmax(0, 1fr);
    gap: 24px;
  }

  .versions {
    display: none;
  }

  .jump {
    position: sticky;
    top: 0;
    z-index: 5;
    display: block;
    padding: 12px 0;
    background: var(--g-bg);
  }
}
</style>
