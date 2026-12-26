import type { Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme-without-fonts'
import { h } from 'vue'

import Landing from './Landing.vue'
import SeedPicker from './SeedPicker.vue'
import Shot from './Shot.vue'
import '@fontsource-variable/google-sans-flex/wght.css'
import '@fontsource-variable/google-sans-code/wght.css'
import './colors.css'
import './style.css'

export default {
  extends: DefaultTheme,
  Layout: () =>
    h(DefaultTheme.Layout, null, {
      'nav-bar-content-after': () => h(SeedPicker),
      'nav-screen-content-after': () => h(SeedPicker, { inline: true }),
    }),
  enhanceApp({ app }) {
    app.component('Landing', Landing)
    app.component('Shot', Shot)
  },
} satisfies Theme
