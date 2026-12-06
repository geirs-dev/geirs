<script setup lang="ts">
defineProps<{ title: string }>()
</script>

<template>
  <div class="feature">
    <h3>{{ title }}</h3>
    <div class="text"><slot /></div>
  </div>
</template>

<style scoped>
.feature h3 {
  margin: 0 0 6px;
  font-size: 14px;
  font-weight: 600;
  color: var(--g-text);
}

.text {
  font-size: 14px;
  line-height: 1.55;
  color: var(--g-muted);
}

.text :deep(p) {
  margin: 0;
  font-size: inherit !important;
  color: inherit !important;
}
</style>
