<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, useId, useSlots } from 'vue'
import LangIcon from './LangIcon.vue'

const labels: Record<string, string> = {
  rust: 'Rust',
  python: 'Python',
  go: 'Go',
  typescript: 'TypeScript',
  swift: 'Swift',
  kotlin: 'Kotlin',
  java: 'Java',
  vue: 'Vue',
  react: 'React',
  solid: 'Solid',
  binary: 'prebuilt binary',
}

const props = withDefaults(defineProps<{ kind?: 'language' | 'framework' | 'install' }>(), {
  kind: 'language',
})

// One choice per kind for every picker on every page, so a reader picks once.
const storageKey = props.kind === 'language' ? 'geirs:lang' : `geirs:${props.kind}`
const pickedEvent = storageKey
const caption = { language: 'Language', framework: 'Framework', install: 'Install method' }[props.kind]

const langs = Object.keys(useSlots())
const id = useId()
const current = ref(langs[0])

const pick = (lang: string) => {
  current.value = lang
  try {
    localStorage.setItem(storageKey, lang)
  } catch {}
  window.dispatchEvent(new CustomEvent(pickedEvent, { detail: lang }))
}

const follow = (e: Event) => {
  const lang = (e as CustomEvent<string>).detail
  if (langs.includes(lang)) current.value = lang
}

onMounted(() => {
  let saved: string | null = null
  try {
    saved = localStorage.getItem(storageKey)
  } catch {}
  if (saved && langs.includes(saved)) current.value = saved
  window.addEventListener(pickedEvent, follow)
})

onBeforeUnmount(() => window.removeEventListener(pickedEvent, follow))
</script>

<template>
  <div class="lang-tabs">
    <fieldset class="segmented">
      <legend class="sr-only">{{ caption }}</legend>
      <label v-for="l in langs" :key="l">
        <input type="radio" class="sr-only" :name="id" :value="l" :checked="l === current" @change="pick(l)" />
        <LangIcon v-if="kind !== 'install'" :name="l" :size="14" />{{ labels[l] ?? l }}
      </label>
    </fieldset>
    <div v-for="l in langs" v-show="l === current" :key="l" class="panel">
      <slot :name="l" />
    </div>
  </div>
</template>

<style scoped>
.lang-tabs {
  margin: 16px 0;
}

.segmented {
  display: inline-flex;
  flex-wrap: wrap;
  margin: 0;
  padding: 0;
  border: 1px solid var(--g-border);
  border-radius: 2px;
}

.segmented label {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 6px 12px;
  font-family: var(--g-mono);
  font-size: 13px;
  color: var(--g-text-2);
  border-right: 1px solid var(--g-border);
  cursor: pointer;
}

.segmented label:last-of-type {
  border-right: 0;
}

.segmented label:hover {
  color: var(--g-text);
  background: var(--g-surface);
}

.segmented label:has(:checked) {
  color: var(--g-bg);
  background: var(--g-text);
}

.segmented label:has(:focus-visible) {
  outline: 2px solid var(--g-accent);
  outline-offset: -2px;
}

.panel {
  margin-top: 4px;
}

.lang-tabs .panel :deep(div[class*='language-']:first-child) {
  margin-top: 0;
}

.lang-tabs .panel :deep(div[class*='language-'] + p) {
  margin-top: 8px !important;
  font-size: 14px;
  color: var(--g-muted);
}
</style>
