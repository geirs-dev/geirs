<script setup lang="ts">
defineProps<{ n: string; title: string }>()
</script>

<template>
  <div class="step">
    <span class="n">{{ n }}</span>
    <div class="content">
      <h3>{{ title }}</h3>
      <div class="text"><slot /></div>
    </div>
  </div>
</template>

<style scoped>
.step {
  display: grid;
  grid-template-columns: 40px minmax(0, 1fr);
  gap: 8px;
  padding: 20px 0;
}

.n {
  font-family: var(--g-mono);
  font-size: 13px;
  color: var(--g-muted);
  line-height: 1.7;
}

h3 {
  margin: 0 0 6px;
  font-family: var(--g-mono);
  font-size: 15px;
  font-weight: 500;
  color: var(--g-text);
}

.text {
  font-size: 14px;
  color: var(--g-muted);
}

.text :deep(p) {
  margin: 0 0 12px !important;
  font-size: inherit !important;
  color: inherit !important;
}

.text :deep(div[class*='language-']) {
  margin: 8px 0 0;
}
</style>
