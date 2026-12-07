<script setup lang="ts">
/**
 * 应用标识：三段条记号（2026-12-07 定稿，替代旧「几件事」字画标）。
 * - 三段条取番茄卡分段进度条的形：前两段实心、第三段空心描边——「今天要做的那几件事」。
 * - 段用 currentColor：主题主色（强调色派生）变化时整枚标跟着变。
 * - 底板用 var(--brand-plate)：浅色下是白、深色下是深底，保持「卡片」的层次。
 *   颜色全部来自主题变量，组件内不写具体色值。
 */
</script>

<template>
  <svg
    class="brand-mark-svg"
    viewBox="0 0 128 128"
    role="img"
    aria-label="几件事"
    focusable="false"
    style="stroke: none"
  >
    <rect x="6" y="6" width="116" height="116" rx="28" fill="var(--brand-plate)" />
    <rect x="26" y="50" width="24" height="28" rx="7" fill="currentColor" />
    <rect x="54" y="50" width="24" height="28" rx="7" fill="currentColor" opacity=".85" />
    <rect x="82" y="52" width="20" height="24" rx="7" fill="none" stroke="currentColor" stroke-width="7" />
  </svg>
</template>
