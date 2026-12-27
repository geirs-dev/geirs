// VitePress's local search marks its overlay as an expanded button and drops focus on close.
export function fixSearchDialog(): () => void {
  let openedOn = ''
  const observer = new MutationObserver((records) => {
    for (const record of records) {
      for (const node of record.addedNodes) {
        if (!(node instanceof HTMLElement) || !node.classList.contains('VPLocalSearchBox')) continue
        openedOn = location.pathname
        node.setAttribute('role', 'dialog')
        node.setAttribute('aria-modal', 'true')
        node.setAttribute('aria-label', 'Search')
        for (const name of ['aria-expanded', 'aria-haspopup', 'aria-labelledby']) node.removeAttribute(name)
      }
      for (const node of record.removedNodes) {
        if (!(node instanceof HTMLElement) || !node.classList.contains('VPLocalSearchBox')) continue
        // The focus trap releases after the node is gone.
        setTimeout(() => {
          if (location.pathname !== openedOn || document.activeElement !== document.body) return
          document.querySelector<HTMLElement>('.VPNavBarSearchButton')?.focus({ preventScroll: true })
        })
      }
    }
  })
  observer.observe(document.body, { childList: true })
  return () => observer.disconnect()
}
