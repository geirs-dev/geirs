// A table wider than the page gets `.wide` (its first column is pinned) and
// a scrollbar of its own, sticky at the bottom of the window, so it can be
// scrolled sideways before its bottom edge is in view. The table's native
// scrollbar is hidden; the two scroll positions are kept equal.

const bars = new WeakMap<HTMLTableElement, HTMLElement>()

function attachBar(table: HTMLTableElement): HTMLElement {
  const known = bars.get(table)
  if (known) return known
  const wrap = document.createElement('div')
  wrap.className = 'table-wrap'
  table.before(wrap)
  wrap.append(table)
  const bar = document.createElement('div')
  bar.className = 'table-scroll'
  bar.setAttribute('aria-hidden', 'true')
  // Browsers make a bare scroll container focusable, and this one duplicates the table's.
  bar.tabIndex = -1
  bar.append(document.createElement('div'))
  wrap.append(bar)
  // Assigning an equal scrollLeft fires no scroll event, so this cannot loop.
  const follow = (from: HTMLElement, to: HTMLElement) =>
    from.addEventListener('scroll', () => {
      if (to.scrollLeft !== from.scrollLeft) to.scrollLeft = from.scrollLeft
    })
  follow(table, bar)
  follow(bar, table)
  bars.set(table, bar)
  return bar
}

// The generated docs leave a cell empty when it continues the one above (the
// Plugins table: a language, then its backends; a role, then more of the
// same). Empty cells merge into the cell above, from the first column
// rightwards: a cell merges only when the cells to its left did, so groups
// never cross a language. A group's first row gets `.group-start` for a
// stronger separator. On GitHub the cells stay empty.
function mergeGroups(table: HTMLTableElement) {
  if (table.dataset.grouped) return
  table.dataset.grouped = 'true'
  const rows = [...(table.tBodies[0]?.rows ?? [])]
  const empty = (cell?: HTMLTableCellElement) => cell?.textContent?.trim() === ''
  if (!rows.some((row, i) => i > 0 && empty(row.cells[0]))) return
  table.classList.add('grouped')
  const above: HTMLTableCellElement[] = []
  rows.forEach((row, i) => {
    let merging = i > 0 && empty(row.cells[0])
    if (i > 0 && !merging) row.classList.add('group-start')
    for (const [c, cell] of [...row.cells].entries()) {
      if (merging && empty(cell) && above[c]) {
        cell.remove()
        above[c].rowSpan += 1
      } else {
        merging = false
        above[c] = cell
      }
    }
  })
}

// A list right after a table, each item `code`: text, annotates the rows
// whose first cell is that code: an info icon with the text as a tooltip,
// and the list goes. The tooltip floats on the body, because the table's
// scroll box would clip it.
const infoIcon =
  '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path fill="currentColor" d="M0 8a8 8 0 1 1 16 0A8 8 0 0 1 0 8Zm8-6.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13ZM6.5 7.75A.75.75 0 0 1 7.25 7h1a.75.75 0 0 1 .75.75v2.75h.25a.75.75 0 0 1 0 1.5h-2a.75.75 0 0 1 0-1.5h.25v-2h-.25a.75.75 0 0 1-.75-.75ZM8 6a1 1 0 1 1 0-2 1 1 0 0 1 0 2Z"/></svg>'

let closing: number | undefined
let shown: HTMLElement | undefined
const keep = () => window.clearTimeout(closing)
// The delay lets the pointer cross from the icon to its tooltip.
const hideSoon = () => {
  keep()
  closing = window.setTimeout(() => shown && hide(shown), 150)
}

function tooltip(): HTMLElement {
  let tip = document.getElementById('cell-tip')
  if (!tip) {
    tip = document.createElement('div')
    tip.id = 'cell-tip'
    tip.className = 'cell-tip'
    tip.setAttribute('role', 'tooltip')
    tip.addEventListener('mouseenter', keep)
    tip.addEventListener('mouseleave', hideSoon)
    window.addEventListener('keydown', (e) => e.key === 'Escape' && shown && hide(shown))
    // Fixed on the window, so it drifts on scroll; a focused icon keeps it, as focusing may scroll.
    const follow = () => shown && (shown === document.activeElement ? place(shown) : hide(shown))
    window.addEventListener('scroll', follow, { passive: true })
    document.body.append(tip)
  }
  return tip
}

function show(button: HTMLElement) {
  keep()
  if (shown) hide(shown)
  shown = button
  const tip = tooltip()
  tip.innerHTML = button.dataset.note ?? ''
  tip.classList.add('open')
  place(button)
  button.setAttribute('aria-describedby', tip.id)
}

function place(button: HTMLElement) {
  const tip = tooltip()
  const r = button.getBoundingClientRect()
  const half = tip.offsetWidth / 2
  const x = Math.min(Math.max(r.left + r.width / 2, half + 8), window.innerWidth - half - 8)
  tip.style.left = `${x}px`
  tip.style.top = `${r.top - 10}px`
}

function hide(button: HTMLElement) {
  tooltip().classList.remove('open')
  button.removeAttribute('aria-describedby')
}

function attachNotes(table: HTMLTableElement) {
  const list = table.nextElementSibling
  if (!(list instanceof HTMLUListElement)) return
  const notes = new Map<string, string>()
  for (const li of list.children) {
    const code = li.firstChild
    if (!(code instanceof HTMLElement) || code.tagName !== 'CODE') return
    const text = li.cloneNode(true) as HTMLElement
    text.firstChild?.remove()
    notes.set(code.textContent ?? '', text.innerHTML.replace(/^:\s*/, ''))
  }
  for (const row of table.tBodies[0]?.rows ?? []) {
    const cell = row.cells[0]
    const name = cell?.textContent?.trim() ?? ''
    const note = notes.get(name)
    if (!cell || !note) continue
    const button = document.createElement('button')
    button.type = 'button'
    button.className = 'cell-info'
    button.setAttribute('aria-label', `About ${name}`)
    button.dataset.note = `<span class="cell-tip-name">${name}</span><span>${note}</span>`
    button.innerHTML = infoIcon
    for (const on of ['mouseenter', 'focus']) button.addEventListener(on, () => show(button))
    button.addEventListener('mouseleave', hideSoon)
    button.addEventListener('blur', () => hide(button))
    cell.append(button)
  }
  list.remove()
}

function markWideTables() {
  for (const table of document.querySelectorAll<HTMLTableElement>('.vp-doc table')) {
    const wide = table.scrollWidth > table.clientWidth + 1
    table.classList.toggle('wide', wide)
    if (wide) table.tabIndex = 0
    else table.removeAttribute('tabindex')
    const bar = wide ? attachBar(table) : bars.get(table)
    if (!bar) continue
    bar.hidden = !wide
    ;(bar.firstElementChild as HTMLElement).style.width = `${table.scrollWidth}px`
    bar.scrollLeft = table.scrollLeft
  }
}

// An empty corner cell is not a header.
function demoteEmptyHeaders(table: HTMLTableElement) {
  for (const th of table.tHead?.querySelectorAll('th') ?? []) {
    if (!th.textContent?.trim()) th.replaceWith(document.createElement('td'))
  }
}

// Prepares a labelled table for the stacked layout of narrow screens. The
// roles are the elements' own: `display: block` drops them in some browsers.
function markStackable(table: HTMLTableElement) {
  const labels = [...(table.tHead?.rows[0]?.cells ?? [])].map((c) => c.textContent?.trim() ?? '')
  if (labels.length < 3 || labels.includes('') || table.classList.contains('grouped')) return
  table.classList.add('stack')
  table.setAttribute('role', 'table')
  for (const section of table.querySelectorAll('thead, tbody')) section.setAttribute('role', 'rowgroup')
  for (const row of table.rows) {
    row.setAttribute('role', 'row')
    for (const [i, cell] of [...row.cells].entries()) {
      cell.setAttribute('role', cell.tagName === 'TH' ? 'columnheader' : 'cell')
      if (cell.tagName === 'TH' || i === 0) continue
      if (labels[i] !== 'Description') cell.dataset.label = labels[i]
      if (cell.textContent?.trim() === '—') cell.dataset.blank = ''
    }
  }
}

export function enhanceTables() {
  for (const table of document.querySelectorAll<HTMLTableElement>('.vp-doc table')) {
    demoteEmptyHeaders(table)
    mergeGroups(table)
    attachNotes(table)
    markStackable(table)
  }
  markWideTables()
}
