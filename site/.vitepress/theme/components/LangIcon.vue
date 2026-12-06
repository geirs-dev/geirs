<script setup lang="ts">
import { frameworkIcons, langIcons } from '../langIcons'

const icons = { ...langIcons, ...frameworkIcons }

defineProps<{ name: string; size?: number }>()
</script>

<template>
  <svg
    class="lang-icon"
    viewBox="0 0 24 24"
    :width="size ?? 16"
    :height="size ?? 16"
    role="img"
    :aria-label="name"
  >
    <path fill="currentColor" :d="icons[name]" />
  </svg>
</template>

<style scoped>
.lang-icon {
  flex: none;
}
</style>
