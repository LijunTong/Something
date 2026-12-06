<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(defineProps<{
  variant?: 'text' | 'block' | 'circle'
  lines?: number
  width?: string
  height?: string
  animated?: boolean
}>(), { variant: 'text', lines: 3, width: '', height: '', animated: true })

const widths = ['100%', '92%', '76%', '88%', '64%']
const lineStyle = computed(() => (index: number) => ({ width: widths[index % widths.length] }))
</script>

<template>
  <div class="ui-skeleton" :class="[`is-${variant}`, { 'is-animated': animated }]" aria-hidden="true">
    <template v-if="variant === 'text'">
      <span v-for="index in Math.max(1, lines)" :key="index" class="ui-skeleton-line" :style="lineStyle(index - 1)" />
    </template>
    <span v-else class="ui-skeleton-block" :style="{ width: width || undefined, height: height || undefined }" />
  </div>
</template>

<style scoped>
.ui-skeleton { display: block; width: 100%; }
.ui-skeleton-line {
  display: block;
  height: 10px;
  margin-bottom: 8px;
  border-radius: var(--r-full);
  background: var(--surface-2);
}
.ui-skeleton-line:last-child { margin-bottom: 0; }
.ui-skeleton-block {
  display: block;
  width: 100%;
  height: 120px;
  border-radius: var(--r-md);
  background: var(--surface-2);
}
.ui-skeleton.is-circle .ui-skeleton-block { width: 40px; height: 40px; border-radius: 50%; }
.ui-skeleton.is-animated .ui-skeleton-line,
.ui-skeleton.is-animated .ui-skeleton-block {
  background: linear-gradient(90deg, var(--surface-2) 25%, var(--border-soft) 45%, var(--surface-2) 65%);
  background-size: 220% 100%;
  animation: ui-skeleton-shimmer 1.5s var(--ease) infinite;
}
@keyframes ui-skeleton-shimmer {
  from { background-position: 180% 0; }
  to { background-position: -60% 0; }
}
@media (prefers-reduced-motion: reduce) {
  .ui-skeleton.is-animated .ui-skeleton-line,
  .ui-skeleton.is-animated .ui-skeleton-block { animation: none; }
}
</style>
