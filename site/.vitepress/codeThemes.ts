import type { ThemeRegistration } from 'shiki'
import rosePineDawn from 'shiki/themes/rose-pine-dawn.mjs'
import rosePineMoon from 'shiki/themes/rose-pine-moon.mjs'

// Colours under WCAG AA's 4.5:1 on --vp-code-block-bg, moved in lightness only.
const readable: Record<string, string> = {
  '#9893a5': '#756f85',
  '#d7827e': '#c44741',
  '#56949f': '#477a83',
  '#907aa9': '#80679d',
  '#b4637a': '#ad556e',
  '#797593': '#726e8c',
  '#ea9d34': '#a16411',
  '#6e6a86': '#8d89a2',
  '#3e8fb0': '#4195b8',
}

const withReadableColors = (theme: ThemeRegistration): ThemeRegistration =>
  JSON.parse(JSON.stringify(theme), (_, value) =>
    typeof value === 'string' ? (readable[value.toLowerCase()] ?? value) : value,
  )

export const codeThemes = {
  light: withReadableColors(rosePineDawn),
  dark: withReadableColors(rosePineMoon),
}
