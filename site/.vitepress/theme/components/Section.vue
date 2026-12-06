<script setup lang="ts">
defineProps<{ title?: string; id?: string; wide?: boolean }>()
</script>

<template>
  <section class="section" :class="{ untitled: !title }" :id="id">
    <h2 v-if="title" class="label">{{ title }}</h2>
    <div class="body" :class="{ wide }"><slot /></div>
  </section>
</template>

<style scoped>
/* The rule spans the whole frame, with a diamond where it meets each side. */
.section {
  position: relative;
  display: grid;
  grid-template-columns: 220px minmax(0, 1fr);
  gap: 24px;
  margin: 0 -48px;
  padding: 72px 48px;
  border-top: 1px solid var(--g-rule);
}

.section.untitled {
  grid-template-columns: minmax(0, 1fr);
  border-top: 0;
}

.section.untitled::before,
.section.untitled::after {
  display: none;
}

.section::before,
.section::after {
  content: '';
  position: absolute;
  top: -5px;
  width: 9px;
  height: 9px;
  background: var(--g-bg);
  border: 1px solid var(--g-rule);
  transform: rotate(45deg);
}

.section::before {
  left: -5px;
}

.section::after {
  right: -5px;
}

.label {
  margin: 0;
  font-family: var(--g-mono);
  font-size: 14px;
  font-weight: 500;
  line-height: 1.6;
  color: var(--g-text);
}

.body {
  max-width: 640px;
  color: var(--g-text-2);
  font-size: 16px;
  line-height: 1.65;
}

.body.wide {
  max-width: none;
}

.body.wide :deep(p:first-child) {
  max-width: 640px;
}

.body :deep(p) {
  margin: 0 0 16px;
}

.body :deep(p:first-child) {
  font-size: 18px;
  color: var(--g-text);
}

.body :deep(a) {
  color: var(--g-text);
  text-decoration: underline;
  text-underline-offset: 3px;
}

.body :deep(code) {
  font-family: var(--g-mono);
  font-size: 0.875em;
}

@media (max-width: 860px) {
  .section {
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
    margin: 0 -16px;
    padding: 48px 16px;
  }

  .section::before,
  .section::after {
    display: none;
  }
}
</style>
