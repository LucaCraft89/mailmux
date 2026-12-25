<script setup lang="ts">
import { withBase } from 'vitepress'

// A screenshot; `dark` names one for the dark theme, `phone` keeps it narrow.
defineProps<{ src: string; alt: string; dark?: string; phone?: boolean; caption?: string }>()
</script>

<template>
  <figure class="shot" :class="{ phone }">
    <img :class="{ 'only-light': dark }" :src="withBase(`/shots/${src}`)" :alt="alt" loading="lazy" />
    <img v-if="dark" class="only-dark" :src="withBase(`/shots/${dark}`)" :alt="alt" loading="lazy" />
    <figcaption v-if="caption">{{ caption }}</figcaption>
  </figure>
</template>
