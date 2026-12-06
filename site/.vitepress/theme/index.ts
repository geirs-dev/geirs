import { onMounted, onUnmounted } from 'vue'
import { onContentUpdated, type Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme'
import '@fontsource-variable/inter'
import '@fontsource/jetbrains-mono/400.css'
import '@fontsource/jetbrains-mono/500.css'
import '@fontsource/jetbrains-mono/700.css'
import './style.css'
import Layout from './components/Layout.vue'
import Section from './components/Section.vue'
import Feature from './components/Feature.vue'
import Step from './components/Step.vue'
import Install from './components/Install.vue'
import FanOut from './components/FanOut.vue'
import LangTabs from './components/LangTabs.vue'
import { enhanceTables } from './tables'
import { addHeadingIcons } from './headingIcons'

export default {
  extends: DefaultTheme,
  Layout,
  setup() {
    onContentUpdated(() => {
      enhanceTables()
      addHeadingIcons()
    })
    onMounted(() => {
      enhanceTables()
      addHeadingIcons()
      window.addEventListener('resize', enhanceTables)
    })
    onUnmounted(() => window.removeEventListener('resize', enhanceTables))
  },
  enhanceApp({ app }) {
    // The landing page's own components are prefixed: a global `Section`
    // would replace the <section> tags VitePress renders through
    // <component :is>.
    app.component('GSection', Section)
    app.component('GFeature', Feature)
    app.component('GStep', Step)
    app.component('GInstall', Install)
    app.component('GFanOut', FanOut)
    app.component('GLangTabs', LangTabs)
  },
} satisfies Theme
