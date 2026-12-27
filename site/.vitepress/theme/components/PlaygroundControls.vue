<script setup lang="ts">
import { computed } from 'vue'
import type { Language } from 'virtual:playground'
import LangIcon from './LangIcon.vue'

const props = defineProps<{ languages: Language[]; labels: Record<string, string> }>()
const lang = defineModel<string>('lang', { required: true })
const models = defineModel<string>('models', { required: true })
const transport = defineModel<string>('transport', { required: true })

const current = computed(() => props.languages.find((l) => l.id === lang.value))
const label = (id: string) => props.labels[id] ?? id
</script>

<template>
  <div class="controls">
    <fieldset class="group">
      <legend class="caption">Language</legend>
      <div class="segmented">
        <label v-for="l in languages" :key="l.id" :title="l.description">
          <input v-model="lang" type="radio" class="sr-only" name="pg-lang" :value="l.id" />
          <LangIcon :name="l.id" :size="14" />{{ label(l.id) }}
        </label>
      </div>
      <select v-model="lang" class="select" aria-label="Language">
        <option v-for="l in languages" :key="l.id" :value="l.id">{{ label(l.id) }}</option>
      </select>
    </fieldset>

    <fieldset class="group">
      <legend class="caption">Models</legend>
      <div class="segmented">
        <label v-for="m in current?.models" :key="m.id" :title="m.description">
          <input v-model="models" type="radio" class="sr-only" name="pg-models" :value="m.id" />
          {{ m.id }}
        </label>
      </div>
      <select v-model="models" class="select" aria-label="Models">
        <option v-for="m in current?.models" :key="m.id" :value="m.id">{{ m.id }}</option>
      </select>
    </fieldset>

    <fieldset class="group">
      <legend class="caption">Transport</legend>
      <div class="segmented">
        <label v-for="t in current?.transports" :key="t.id" :title="t.description">
          <input v-model="transport" type="radio" class="sr-only" name="pg-transport" :value="t.id" />
          {{ t.id }}
        </label>
      </div>
      <select v-model="transport" class="select" aria-label="Transport">
        <option v-for="t in current?.transports" :key="t.id" :value="t.id">{{ t.id }}</option>
      </select>
    </fieldset>
  </div>
</template>

<style scoped>
.controls {
  display: flex;
  flex-wrap: wrap;
  gap: 16px 32px;
}

.group {
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
}

.caption {
  margin-bottom: 8px;
  padding: 0;
  font-family: var(--g-mono);
  font-size: 11px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--g-muted);
}

.segmented {
  display: inline-flex;
  flex-wrap: wrap;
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
  background: transparent;
  border-right: 1px solid var(--g-border);
  cursor: pointer;
}

.segmented label:last-child {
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

.select {
  display: none;
  width: 100%;
  padding: 8px 32px 8px 10px;
  font-family: var(--g-mono);
  font-size: 14px;
  color: var(--g-text);
  background: var(--g-bg)
    url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Cpath fill='%236e6e73' d='M3.47 5.97a.75.75 0 0 1 1.06 0L8 9.44l3.47-3.47a.75.75 0 1 1 1.06 1.06l-4 4a.75.75 0 0 1-1.06 0l-4-4a.75.75 0 0 1 0-1.06Z'/%3E%3C/svg%3E")
    no-repeat right 10px center / 14px;
  border: 1px solid var(--g-border);
  border-radius: 2px;
  appearance: none;
}

@media (max-width: 900px) {
  .controls {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }

  .segmented {
    display: none;
  }

  .select {
    display: block;
  }
}

@media (max-width: 480px) {
  .controls {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
