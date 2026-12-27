// VitePress opens external links in a new tab; say so to screen readers.
export function noteNewTabs() {
  for (const a of document.querySelectorAll('.landing a[target="_blank"]:not([aria-label])')) {
    if (a.querySelector('.new-tab')) continue
    const note = document.createElement('span')
    note.className = 'new-tab sr-only'
    note.textContent = ' (opens in a new tab)'
    a.append(note)
  }
}
