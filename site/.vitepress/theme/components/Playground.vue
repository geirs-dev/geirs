<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { generator, languages, spec, targets, type File } from 'virtual:playground'
import PlaygroundControls from './PlaygroundControls.vue'
import PlaygroundTree from './PlaygroundTree.vue'

const labels: Record<string, string> = {
  go: 'Go',
  java: 'Java',
  kotlin: 'Kotlin',
  python: 'Python',
  rust: 'Rust',
  swift: 'Swift',
  typescript: 'TypeScript',
}

const NONE = 'none'
const initial = languages.find((l) => l.id === 'rust') ?? languages[0]

const lang = ref(initial.id)
const models = ref(initial.models[0].id)
const transport = ref(initial.transports.find((t) => t.id !== NONE)?.id ?? NONE)
const file = ref('')
const files = ref<File[]>([])
const ready = ref(false)

const language = computed(() => languages.find((l) => l.id === lang.value) ?? initial)
const key = computed(() => `${lang.value}.${models.value}.${transport.value}`)
const current = computed(() => files.value.find((f) => f.path === file.value))
const paths = computed(() => files.value.map((f) => f.path))

const SOURCE = /\.(rs|py|go|ts|swift|kt|java)$/
const NOT_MAIN = /(^|\/)(tests?|__init__\.py|index\.ts|mod\.rs|lib\.rs|doc\.go)(\/|$)/

/** The file to open first: the client, or the models without a transport. */
function pick(list: File[]): string {
  const sources = list.filter((f) => SOURCE.test(f.path) && !NOT_MAIN.test(f.path))
  const prefer = transport.value === NONE ? /model/i : /client/i
  return (
    sources.find((f) => prefer.test(f.path))?.path ??
    sources.find((f) => /model/i.test(f.path))?.path ??
    sources[0]?.path ??
    list[0]?.path ??
    ''
  )
}

// A language switch keeps the backends when the new language has them.
watch(lang, () => {
  const l = language.value
  if (!l.models.some((m) => m.id === models.value)) models.value = l.models[0].id
  if (!l.transports.some((t) => t.id === transport.value)) {
    transport.value = l.transports.find((t) => t.id !== NONE)?.id ?? NONE
  }
})

let loading = 0
async function load() {
  const token = ++loading
  const loader = targets[key.value]
  const list = loader ? (await loader()).default : []
  if (token !== loading) return
  files.value = list
  if (!list.some((f) => f.path === file.value)) file.value = pick(list)
}

function readQuery() {
  const q = new URLSearchParams(window.location.search)
  const l = languages.find((x) => x.id === q.get('lang'))
  if (!l) return
  lang.value = l.id
  const m = q.get('models')
  models.value = l.models.some((x) => x.id === m) ? m! : l.models[0].id
  const t = q.get('transport')
  transport.value = l.transports.some((x) => x.id === t) ? t! : (l.transports.find((x) => x.id !== NONE)?.id ?? NONE)
  file.value = q.get('file') ?? ''
}

function writeQuery() {
  const q = new URLSearchParams({ lang: lang.value, models: models.value, transport: transport.value })
  if (file.value) q.set('file', file.value)
  history.replaceState(history.state, '', `${window.location.pathname}?${q}${window.location.hash}`)
}

// Pane widths in px, set once the user drags a divider; until then the grid's own ratios apply.
const MIN = { spec: 160, files: 170, output: 260 }
const WIDTHS_KEY = 'geirs.playground.panes'
const root = ref<HTMLDivElement>()
const panes = ref<HTMLDivElement>()
const widths = ref<{ spec: number; files: number } | null>(null)
const dragging = ref(false)

const size = ref({ total: 0, spec: 0, files: 0 })
async function syncSize() {
  await nextTick()
  size.value = measure() ?? size.value
}
watch(widths, syncSize)

const columns = computed(() =>
  widths.value ? `${widths.value.spec}px ${widths.value.files}px minmax(0, 1fr)` : undefined,
)

function measure() {
  const el = panes.value
  if (!el) return null
  const [spec, files] = Array.from(el.querySelectorAll<HTMLElement>(':scope > .pane'))
  return { total: el.clientWidth, spec: spec.offsetWidth, files: files.offsetWidth }
}

function clamp(next: { spec: number; files: number }, total: number) {
  const spec = Math.max(MIN.spec, Math.min(next.spec, total - MIN.files - MIN.output))
  const files = Math.max(MIN.files, Math.min(next.files, total - spec - MIN.output))
  return { spec: Math.round(spec), files: Math.round(files) }
}

function save() {
  try {
    if (widths.value) localStorage.setItem(WIDTHS_KEY, JSON.stringify(widths.value))
    else localStorage.removeItem(WIDTHS_KEY)
  } catch {
    // Storage blocked: the widths last for this visit only.
  }
}

function resize(divider: 'spec' | 'files', delta: number) {
  const m = measure()
  if (!m) return
  const base = widths.value ?? { spec: m.spec, files: m.files }
  const shift = Math.max(delta, MIN.spec - base.spec)
  const next =
    divider === 'spec'
      ? { spec: base.spec + shift, files: Math.max(MIN.files, base.files - shift) }
      : { spec: base.spec, files: base.files + delta }
  widths.value = clamp(next, m.total)
}

function startDrag(divider: 'spec' | 'files', event: PointerEvent) {
  const handle = event.currentTarget as HTMLElement
  handle.setPointerCapture(event.pointerId)
  dragging.value = true
  let last = event.clientX
  const move = (e: PointerEvent) => {
    resize(divider, e.clientX - last)
    last = e.clientX
  }
  const stop = () => {
    dragging.value = false
    handle.removeEventListener('pointermove', move)
    handle.removeEventListener('pointerup', stop)
    handle.removeEventListener('pointercancel', stop)
    save()
  }
  handle.addEventListener('pointermove', move)
  handle.addEventListener('pointerup', stop)
  handle.addEventListener('pointercancel', stop)
}

function nudge(divider: 'spec' | 'files', event: KeyboardEvent) {
  const step = event.shiftKey ? 64 : 16
  if (event.key === 'ArrowLeft') resize(divider, -step)
  else if (event.key === 'ArrowRight') resize(divider, step)
  else return
  event.preventDefault()
  save()
}

function reset() {
  widths.value = null
  save()
}

function refit() {
  const m = measure()
  if (m && widths.value) widths.value = clamp(widths.value, m.total)
  syncSize()
}

const range = (divider: 'spec' | 'files') => ({
  'aria-valuenow': size.value[divider],
  'aria-valuemin': MIN[divider],
  'aria-valuemax': Math.max(size.value[divider], size.value.total - MIN.output - (divider === 'spec' ? MIN.files : size.value.spec)),
  'aria-valuetext': `${size.value[divider]} pixels`,
})

function step(divider: 'spec' | 'files', delta: number) {
  resize(divider, delta)
  save()
}

onBeforeUnmount(() => window.removeEventListener('resize', refit))

onMounted(async () => {
  try {
    const stored = JSON.parse(localStorage.getItem(WIDTHS_KEY) ?? 'null')
    if (stored && typeof stored.spec === 'number' && typeof stored.files === 'number') widths.value = stored
  } catch {
    // Unreadable or blocked storage: start from the default ratios.
  }
  window.addEventListener('resize', refit)
  refit()
  readQuery()
  await load()
  ready.value = true
  // Open on the playground itself, with the site header scrolled out of view.
  if (window.scrollY === 0 && root.value) {
    await nextTick()
    window.scrollTo({ top: root.value.getBoundingClientRect().top - 24, behavior: 'instant' })
  }
  writeQuery()
  watch(key, load)
  watch([key, file], writeQuery)
})
</script>

<template>
  <div ref="root" class="playground">
    <header class="intro">
      <div>
        <h1>Playground</h1>
        <p>
          See what geirs generates from one small spec, for every language, model backend and transport. Each
          file is real output from {{ generator }}.
        </p>
      </div>
      <PlaygroundControls
        v-model:lang="lang"
        v-model:models="models"
        v-model:transport="transport"
        :languages="languages"
        :labels="labels"
      />
    </header>

    <div ref="panes" class="panes" :class="{ dragging }" :style="{ gridTemplateColumns: columns }">
      <section class="pane spec" aria-label="Sample spec">
        <div class="bar">
          <span class="name">{{ spec.path }}</span>
          <span class="note">sample spec, read-only</span>
        </div>
        <div class="body code" v-html="spec.html" />
      </section>

      <div class="divider" :style="{ left: widths ? `${widths.spec}px` : 'calc(100% * 5 / 16)' }">
        <div
          class="handle"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize the spec pane"
          tabindex="0"
          v-bind="range('spec')"
          @pointerdown.prevent="startDrag('spec', $event)"
          @keydown="nudge('spec', $event)"
          @dblclick="reset"
        />
        <button type="button" class="step less" aria-label="Narrow the spec pane" @click="step('spec', -64)">‹</button>
        <button type="button" class="step more" aria-label="Widen the spec pane" @click="step('spec', 64)">›</button>
      </div>

      <section class="pane files" aria-label="Generated files">
        <div class="bar">
          <span class="name">Generated</span>
          <span class="note">{{ files.length }} files</span>
        </div>
        <div class="body">
          <PlaygroundTree v-if="ready" v-model="file" :paths="paths" />
        </div>
      </section>

      <div class="divider" :style="{ left: widths ? `${widths.spec + widths.files}px` : 'calc(100% * 8 / 16)' }">
        <div
          class="handle"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize the file tree"
          tabindex="0"
          v-bind="range('files')"
          @pointerdown.prevent="startDrag('files', $event)"
          @keydown="nudge('files', $event)"
          @dblclick="reset"
        />
        <button type="button" class="step less" aria-label="Narrow the file tree" @click="step('files', -64)">‹</button>
        <button type="button" class="step more" aria-label="Widen the file tree" @click="step('files', 64)">›</button>
      </div>

      <section class="pane output" aria-label="Generated code">
        <div class="bar">
          <span class="name">{{ current?.path ?? '' }}</span>
          <span v-if="current" class="note">{{ current.lines }} lines</span>
        </div>
        <div v-if="current" :key="key + current.path" class="body code" v-html="current.html" />
        <div v-else class="body empty">{{ ready ? 'Pick a file.' : 'Loading…' }}</div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.playground {
  display: flex;
  flex-direction: column;
  gap: 24px;
}

.intro {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 20px;
}

.intro h1 {
  margin: 0 0 8px;
  font-family: var(--g-mono);
  font-size: 28px;
  font-weight: 500;
  letter-spacing: -0.02em;
}

.intro p {
  max-width: 60ch;
  margin: 0;
  font-size: 15px;
  line-height: 1.6;
  color: var(--g-text-2);
}

.panes {
  position: relative;
  display: grid;
  grid-template-columns: minmax(0, 5fr) minmax(0, 3fr) minmax(0, 8fr);
  height: max(560px, calc(100vh - 272px));
  border: 1px solid var(--g-border-muted);
  border-radius: 2px;
}

.pane {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

.pane ~ .pane {
  border-left: 1px solid var(--g-border-muted);
}

/* A wide, invisible grip centred on each pane border. */
.divider {
  position: absolute;
  top: 0;
  bottom: 0;
  z-index: 2;
  width: 9px;
  margin-left: -4px;
}

.handle {
  height: 100%;
  cursor: col-resize;
  touch-action: none;
}

.handle::after {
  content: '';
  position: absolute;
  top: 0;
  bottom: 0;
  left: 4px;
  width: 1px;
  background: transparent;
  transition: background 120ms;
}

.handle:hover::after,
.handle:focus-visible::after,
.dragging .handle::after {
  background: var(--g-accent);
}

.handle:focus-visible {
  outline: none;
}

.step {
  position: absolute;
  top: calc(50% - 12px);
  width: 24px;
  height: 24px;
  color: var(--g-text);
  background: var(--g-bg);
  border: 1px solid var(--g-accent);
  border-radius: 2px;
  cursor: pointer;
  opacity: 0;
  pointer-events: none;
}

.less {
  right: 100%;
}

.more {
  left: 100%;
}

.divider:hover .step,
.divider:focus-within .step {
  opacity: 1;
  pointer-events: auto;
}

.dragging {
  cursor: col-resize;
  user-select: none;
}

.bar {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 14px;
  font-family: var(--g-mono);
  font-size: 12px;
  border-bottom: 1px solid var(--g-border-muted);
  background: var(--g-surface);
}

.name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--g-text);
}

.note {
  flex: none;
  font-size: 11px;
  color: var(--g-muted);
}

.body {
  flex: 1;
  min-height: 0;
  overflow: auto;
}

.empty {
  padding: 16px;
  font-family: var(--g-mono);
  font-size: 13px;
  color: var(--g-muted);
}

.code :deep(pre) {
  margin: 0;
  padding: 12px 0;
  width: max-content;
  min-width: 100%;
  background: transparent !important;
}

.code :deep(code) {
  display: block;
  font-family: var(--g-mono);
  font-size: 12.5px;
  line-height: 1.65;
  counter-reset: line;
}

.code :deep(.line) {
  display: inline-block;
  width: 100%;
  padding-right: 16px;
}

.code :deep(.line)::before {
  counter-increment: line;
  content: counter(line);
  display: inline-block;
  width: 3.5ch;
  margin-right: 16px;
  text-align: right;
  color: var(--g-muted);
  user-select: none;
}

.code :deep(.shiki span) {
  color: var(--shiki-light);
}

.dark .code :deep(.shiki span) {
  color: var(--shiki-dark);
}

/* Two GitHub theme colours fall under 4.5:1; only !important beats Shiki's inline properties. */
.code :deep(.shiki span[style*='--shiki-light:#E36209']) {
  --shiki-light: #b35000 !important;
}

.code :deep(.shiki span[style*='--shiki-dark:#6A737D']) {
  --shiki-dark: #818e99 !important;
}

@media (max-width: 900px) {
  .divider {
    display: none;
  }

  .panes {
    display: flex;
    flex-direction: column;
    height: auto;
    border: 0;
    gap: 16px;
  }

  .pane {
    border: 1px solid var(--g-border-muted);
  }

  .pane ~ .pane {
    border-left: 1px solid var(--g-border-muted);
  }

  /* Fixed, not max, heights: both panes fill in after load, and the spec pane below must not move.
     `flex: none`, or the flex basis wins over `height` in this unsized column. */
  .body {
    flex: none;
  }

  .files .body {
    height: 240px;
  }

  .spec {
    order: 1;
  }

  .output .body {
    height: 70vh;
  }

  .spec .body {
    max-height: 50vh;
  }

  .code :deep(code) {
    font-size: 12px;
  }
}
</style>
