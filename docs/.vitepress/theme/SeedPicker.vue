<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'

defineProps<{ inline?: boolean }>()

const seeds = [
  ['#228b22', 'Forest green'],
  ['#00696e', 'Teal'],
  ['#1e6fd9', 'Blue'],
  ['#6750a4', 'Violet'],
  ['#b3266b', 'Raspberry'],
  ['#b3441e', 'Terracotta'],
  ['#8a6a00', 'Ochre'],
]
const open = ref(false)
const picked = ref(seeds[0][0])
const root = ref<HTMLElement>()

async function pick(seed: string) {
  const { DEFAULT_SEED, schemeCss } = await import('./scheme')
  picked.value = seed
  document.getElementById('md-picked')?.remove()
  if (seed === DEFAULT_SEED) {
    localStorage.removeItem('mailmux-colors')
    localStorage.removeItem('mailmux-seed')
    return
  }
  const css = schemeCss(seed).replace(':root{', 'html:root{').replace('.dark{', 'html.dark:root{')
  const style = document.createElement('style')
  style.id = 'md-picked'
  style.textContent = css
  document.head.append(style)
  localStorage.setItem('mailmux-colors', css)
  localStorage.setItem('mailmux-seed', seed)
}

const outside = (e: Event) => {
  if (!root.value?.contains(e.target as Node)) open.value = false
}
const escape = (e: KeyboardEvent) => {
  if (e.key === 'Escape') open.value = false
}
onMounted(() => {
  picked.value = localStorage.getItem('mailmux-seed') ?? seeds[0][0]
  document.addEventListener('click', outside)
  document.addEventListener('keydown', escape)
})
onBeforeUnmount(() => {
  document.removeEventListener('click', outside)
  document.removeEventListener('keydown', escape)
})
</script>

<template>
  <div ref="root" class="seed" :class="{ inline }">
    <button v-if="!inline" class="seed-button" aria-label="Colour of this site" :aria-expanded="open" @click="open = !open">
      <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
        <path fill="currentColor" d="M12 22a10 10 0 1 1 10-10c0 3-2.4 4.5-4.6 4.5h-1.8c-.9 0-1.5.7-1.5 1.4 0 .9.7 1.2.7 2.2 0 1.1-1 1.9-2.8 1.9ZM6.5 13a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Zm3-4a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Zm5 0a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Zm3 4a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Z" />
      </svg>
    </button>
    <div v-if="open || inline" class="seed-menu" role="group" aria-label="Colour of this site">
      <button
        v-for="[color, name] in seeds"
        :key="color"
        :style="{ background: color }"
        :title="name"
        :aria-label="name"
        :aria-pressed="picked === color"
        @click="pick(color)"
      />
    </div>
  </div>
</template>
