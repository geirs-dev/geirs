<script setup lang="ts">
import { ref } from 'vue'

const props = defineProps<{ command: string }>()
const copied = ref(false)

async function copy() {
  try {
    await navigator.clipboard.writeText(props.command)
    copied.value = true
    setTimeout(() => (copied.value = false), 1500)
  } catch {
    // Clipboard blocked: the command stays selectable.
  }
}
</script>

<template>
  <div class="install">
    <code><span class="prompt">$</span> {{ command }}</code>
    <button type="button" :class="{ copied }" aria-label="Copy the command" @click="copy">
      <svg v-if="copied" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
        <path d="M3.5 8.5l3 3 6-7" />
      </svg>
      <svg v-else viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
        <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
        <path d="M10.5 3.5v-.5A1 1 0 0 0 9.5 2h-6A1 1 0 0 0 2.5 3v6a1 1 0 0 0 1 1h.5" />
      </svg>
    </button>
    <span class="sr-only" role="status">{{ copied ? 'Copied' : '' }}</span>
  </div>
</template>

<style scoped>
.install {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 16px;
  padding: 5px 5px 5px 16px;
  background: var(--g-surface);
  border: 1px solid var(--g-border-muted);
  border-radius: 2px;
  font-family: var(--g-mono);
  font-size: 14px;
  max-width: 100%;
}

code {
  min-width: 0;
  color: var(--g-text);
  white-space: nowrap;
  overflow-x: auto;
}

@media (max-width: 640px) {
  .install {
    display: flex;
    align-items: flex-start;
  }

  code {
    white-space: normal;
    overflow-wrap: anywhere;
  }
}

.prompt {
  color: var(--g-muted);
  user-select: none;
}

button {
  display: grid;
  flex: none;
  place-items: center;
  width: 30px;
  height: 30px;
  color: var(--g-muted);
  border: 1px solid var(--g-border);
  border-radius: 2px;
}

button:hover,
button.copied {
  color: var(--g-text);
  border-color: var(--g-text-2);
}

button svg {
  display: block;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.4;
  stroke-linecap: round;
  stroke-linejoin: round;
}
</style>
