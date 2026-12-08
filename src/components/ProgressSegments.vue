<script setup lang="ts">
import { computed } from 'vue'

/**
 * 按任务分段的进度条：一个任务一段（与番茄卡分段进度同构）。
 * done/total 来自项目统计；段数上限 30，超出时按比例折算到 30 段内。
 * 颜色走令牌：已完段用 color prop（项目色）或默认 --primary，未完段用 --border-soft。
 */
const props = withDefaults(defineProps<{ done: number; total: number; color?: string | null; max?: number }>(), {
  max: 30,
  color: null
})
const segs = computed(() => {
  const total = Math.max(0, props.total)
  const n = Math.min(total, props.max)
  const filled = total === 0 ? 0 : Math.round((Math.min(props.done, total) / total) * n)
  return { n, filled }
})
const pct = computed(() => (props.total ? Math.round((props.done / props.total) * 100) : 0))
</script>

<template>
  <div class="segs" role="progressbar" :aria-valuenow="pct" aria-valuemin="0" aria-valuemax="100" :aria-label="'进度 ' + pct + '%'">
    <i v-for="i in segs.n" :key="i" :class="{ on: i <= segs.filled }" :style="i <= segs.filled && color ? { background: color } : undefined" />
  </div>
</template>

<style scoped>
.segs { display: flex; gap: 3px; height: 8px; align-items: stretch; }
.segs i { flex: 1 1 0; min-width: 3px; border-radius: 2px; background: var(--border-soft); }
.segs i.on { background: var(--primary); }
.segs i:first-child { border-radius: 3px 0 0 3px; }
.segs i:last-child { border-radius: 0 3px 3px 0; }
.segs i:only-child { border-radius: 3px; }
</style>
