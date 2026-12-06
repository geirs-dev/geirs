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
}

const props = withDefaults(defineProps<{ kind?: 'language' | 'framework' }>(), {
  kind: 'language',
})

// One choice per kind for every picker on every page, so a reader picks once.
const storageKey = props.kind === 'language' ? 'geirs:lang' : `geirs:${props.kind}`
const pickedEvent = storageKey
const caption = props.kind === 'language' ? 'Language' : 'Framework'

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
    <div class="segmented" role="radiogroup" :aria-labelledby="id">
      <span :id="id" class="sr-only">{{ caption }}</span>
      <button
        v-for="l in langs"
        :key="l"
        type="button"
        role="radio"
        :aria-checked="l === current"
        @click="pick(l)"
      >
        <LangIcon :name="l" :size="14" />{{ labels[l] ?? l }}
      </button>
    </div>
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
  border: 1px solid var(--g-border);
  border-radius: 2px;
}

.segmented button {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 6px 12px;
  font-family: var(--g-mono);
  font-size: 13px;
  color: var(--g-text-2);
  background: transparent;
  border-right: 1px solid var(--g-border);
  cursor: pointer;
}

.segmented button:last-of-type {
  border-right: 0;
}

.segmented button:hover {
  color: var(--g-text);
  background: var(--g-surface);
}

.segmented button[aria-checked='true'] {
  color: var(--g-bg);
  background: var(--g-text);
}

.segmented button:focus-visible {
  outline: 2px solid var(--g-accent);
  outline-offset: -2px;
}

.panel :deep(div[class*='language-']) {
  margin-top: 8px;
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip: rect(0 0 0 0);
  white-space: nowrap;
}
</style>
