<script setup lang="ts">
/**
 * 空态插画：琥珀细线的定制线性图（替代 Naive 默认灰色「文件夹+×」）。
 * kind: feed=rss 文档 / mail=信封 / report=报告页 / weather=云 / inbox=收件箱 / list=清单
 * 线条用 currentColor，容器色由调用处控制（muted），不写死色值。
 */
withDefaults(defineProps<{ kind?: string; size?: number }>(), { kind: 'list', size: 56 })
</script>

<template>
  <svg
    class="empty-art"
    :width="size"
    :height="size"
    :style="{ width: size + 'px', height: size + 'px', color: 'var(--primary)' }"
    viewBox="0 0 48 48"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    aria-hidden="true"
  >
    <g stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".55">
      <template v-if="kind === 'feed'">
        <rect x="10" y="10" width="28" height="28" rx="4" />
        <path d="M16 30 a6 6 0 0 1 6 6" opacity=".8" />
        <path d="M16 24 a12 12 0 0 1 12 12" opacity=".6" />
        <circle cx="17" cy="35" r="1.6" fill="currentColor" stroke="none" />
      </template>
      <template v-else-if="kind === 'mail'">
        <rect x="9" y="13" width="30" height="22" rx="3" />
        <path d="M10 15 L24 26 L38 15" />
      </template>
      <template v-else-if="kind === 'report'">
        <path d="M13 9 h17 l7 7 v23 h-24 Z" />
        <path d="M30 9 v7 h7" />
        <path d="M18 22 h12" opacity=".7" />
        <path d="M18 27 h12" opacity=".7" />
        <path d="M18 32 h8" opacity=".7" />
      </template>
      <template v-else-if="kind === 'weather'">
        <path d="M14 30 a6 6 0 0 1 2-11.7 a8 8 0 0 1 15.5-2 a6.5 6.5 0 0 1 2.5 12.7" />
        <path d="M20 36 l-2 4" opacity=".7" />
        <path d="M27 36 l-2 4" opacity=".7" />
        <path d="M34 36 l-2 4" opacity=".7" />
      </template>
      <template v-else-if="kind === 'inbox'">
        <path d="M10 20 h9 l3 5 h4 l3-5 h9 v16 a3 3 0 0 1-3 3 H13 a3 3 0 0 1-3-3 Z" />
        <path d="M10 20 v-4 a3 3 0 0 1 3-3 h22 a3 3 0 0 1 3 3 v4" opacity=".8" />
      </template>
      <template v-else>
        <rect x="10" y="10" width="28" height="28" rx="4" />
        <path d="M16 20 h16" opacity=".7" />
        <path d="M16 26 h16" opacity=".7" />
        <path d="M16 32 h10" opacity=".7" />
      </template>
    </g>
  </svg>
</template>

<style>
/* Naive 空态槽会把图标压到 18px 且继承很淡的颜色：双类选择器压过其规则，锁定尺寸与主题色 */
.empty-art.empty-art { display: block; width: 64px; height: 64px; margin: 0 auto 10px; color: var(--primary); }
.empty-art.empty-art g { opacity: .85; }
</style>
