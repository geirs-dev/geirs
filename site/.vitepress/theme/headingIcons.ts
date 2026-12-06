import { langIcons } from './langIcons'

const SVG = 'http://www.w3.org/2000/svg'

// Markdown headings get their language icon here, so their ids stay the
// plain slugs: the geirs.toml reference (generated, so it cannot hold
// components) has `## <Language> options`, the configuration guide
// `### <Language>`.
export function addHeadingIcons() {
  const headings = document.querySelectorAll<HTMLElement>('.vp-doc h2[id$="-options"], .vp-doc h3[id]')
  for (const h of headings) {
    const lang = h.tagName === 'H2' ? h.id.slice(0, -'-options'.length) : h.id
    const path = langIcons[lang]
    if (!path || h.querySelector('.lang-icon')) continue
    const svg = document.createElementNS(SVG, 'svg')
    svg.setAttribute('class', 'lang-icon')
    svg.setAttribute('viewBox', '0 0 24 24')
    svg.setAttribute('aria-hidden', 'true')
    const p = document.createElementNS(SVG, 'path')
    p.setAttribute('fill', 'currentColor')
    p.setAttribute('d', path)
    svg.append(p)
    h.prepend(svg)
  }
}
