import type { ThemeRegistration } from 'shiki'
import ayuDark from 'shiki/themes/ayu-dark.mjs'
import oneLight from 'shiki/themes/one-light.mjs'

// Colours under WCAG AA's 4.5:1 on the theme's own background, moved in lightness only.
const readable: Record<string, string> = {
  '#a0a1a7': '#707179',
  '#c18401': '#986801',
  '#4078f2': '#2968f0',
  '#0184bc': '#0179ac',
  '#e45649': '#d82f20',
  '#50a14f': '#3f7f3e',
  '#5a6673': '#738191',
  '#39bae680': '#39bae6',
}

const withReadableColors = (theme: ThemeRegistration): ThemeRegistration =>
  JSON.parse(JSON.stringify(theme), (_, value) =>
    typeof value === 'string' ? (readable[value.toLowerCase()] ?? value) : value,
  )

export const codeThemes = {
  light: withReadableColors(oneLight),
  dark: withReadableColors(ayuDark),
}
