<script setup lang="ts">
import { computed, ref } from 'vue'

const props = defineProps<{ paths: string[] }>()
const selected = defineModel<string>({ required: true })

type Dir = { dirs: Map<string, Dir>; files: string[] }
type Row = { depth: number; name: string; dir?: string; file?: string }

const collapsed = ref(new Set<string>())

// A directory with a single subdirectory and no file shares its row
// (`src/main/kotlin/petstore`), as in an editor's compact folders.
const rows = computed(() => {
  const root: Dir = { dirs: new Map(), files: [] }
  for (const path of props.paths) {
    const parts = path.split('/')
    let d = root
    for (const part of parts.slice(0, -1)) {
      if (!d.dirs.has(part)) d.dirs.set(part, { dirs: new Map(), files: [] })
      d = d.dirs.get(part)!
    }
    d.files.push(path)
  }
  const out: Row[] = []
  const walk = (d: Dir, prefix: string, depth: number) => {
    for (const [name, sub] of [...d.dirs].sort(([a], [b]) => a.localeCompare(b))) {
      let label = name
      let node = sub
      while (node.files.length === 0 && node.dirs.size === 1) {
        const [[n, only]] = [...node.dirs]
        label += `/${n}`
        node = only
      }
      const dir = prefix + label
      out.push({ depth, name: label, dir })
      if (!collapsed.value.has(dir)) walk(node, `${dir}/`, depth + 1)
    }
    for (const file of [...d.files].sort()) {
      out.push({ depth, name: file.slice(prefix.length), file })
    }
  }
  walk(root, '', 0)
  return out
})

function toggle(dir: string) {
  const next = new Set(collapsed.value)
  if (!next.delete(dir)) next.add(dir)
  collapsed.value = next
}
</script>

<template>
  <ul class="tree" role="tree" aria-label="Generated files">
    <li v-for="row in rows" :key="row.dir ?? row.file" role="none">
      <button
        v-if="row.dir"
        type="button"
        class="row dir"
        role="treeitem"
        :aria-expanded="!collapsed.has(row.dir)"
        :style="{ paddingLeft: `${12 + row.depth * 14}px` }"
        @click="toggle(row.dir)"
      >
        <span class="chevron" aria-hidden="true">{{ collapsed.has(row.dir) ? '▸' : '▾' }}</span>{{ row.name }}/
      </button>
      <button
        v-else
        type="button"
        class="row file"
        role="treeitem"
        :aria-selected="row.file === selected"
        :style="{ paddingLeft: `${26 + row.depth * 14}px` }"
        @click="selected = row.file!"
      >
        {{ row.name }}
      </button>
    </li>
  </ul>
</template>

<style scoped>
.tree {
  margin: 0;
  padding: 6px 0;
  list-style: none;
}

.row {
  display: flex;
  align-items: center;
  width: 100%;
  padding: 3px 12px;
  font-family: var(--g-mono);
  font-size: 12.5px;
  line-height: 1.6;
  text-align: left;
  white-space: nowrap;
  color: var(--g-text-2);
  background: transparent;
  cursor: pointer;
}

.row:hover {
  color: var(--g-text);
  background: var(--g-surface);
}

.row:focus-visible {
  outline: 2px solid var(--g-accent);
  outline-offset: -2px;
}

.dir {
  color: var(--g-muted);
}

.chevron {
  display: inline-block;
  width: 14px;
  font-size: 10px;
}

.file[aria-selected='true'] {
  color: var(--g-text);
  font-weight: 500;
  background: var(--vp-c-brand-soft);
  box-shadow: inset 2px 0 0 var(--g-accent);
}
</style>
