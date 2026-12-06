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
    <div class="group">
      <span id="pg-lang" class="caption">Language</span>
      <div class="segmented" role="radiogroup" aria-labelledby="pg-lang">
        <button
          v-for="l in languages"
          :key="l.id"
          type="button"
          role="radio"
          :aria-checked="l.id === lang"
          :title="l.description"
          @click="lang = l.id"
        >
          <LangIcon :name="l.id" :size="14" />{{ label(l.id) }}
        </button>
      </div>
      <select v-model="lang" class="select" aria-labelledby="pg-lang">
        <option v-for="l in languages" :key="l.id" :value="l.id">{{ label(l.id) }}</option>
      </select>
    </div>

    <div class="group">
      <span id="pg-models" class="caption">Models</span>
      <div class="segmented" role="radiogroup" aria-labelledby="pg-models">
        <button
          v-for="m in current?.models"
          :key="m.id"
          type="button"
          role="radio"
          :aria-checked="m.id === models"
          :title="m.description"
          @click="models = m.id"
        >
          {{ m.id }}
        </button>
      </div>
      <select v-model="models" class="select" aria-labelledby="pg-models">
        <option v-for="m in current?.models" :key="m.id" :value="m.id">{{ m.id }}</option>
      </select>
    </div>

    <div class="group">
      <span id="pg-transport" class="caption">Transport</span>
      <div class="segmented" role="radiogroup" aria-labelledby="pg-transport">
        <button
          v-for="t in current?.transports"
          :key="t.id"
          type="button"
          role="radio"
          :aria-checked="t.id === transport"
          :title="t.description"
          @click="transport = t.id"
        >
          {{ t.id }}
        </button>
      </div>
      <select v-model="transport" class="select" aria-labelledby="pg-transport">
        <option v-for="t in current?.transports" :key="t.id" :value="t.id">{{ t.id }}</option>
      </select>
    </div>
  </div>
</template>

<style scoped>
.controls {
  display: flex;
  flex-wrap: wrap;
  gap: 16px 32px;
}

.group {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
}

.caption {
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

.segmented button:last-child {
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
