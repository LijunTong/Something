<script setup lang="ts">
// 页头组件：面包屑/返回钮/大标题/副标题已按用户要求整体移除，
// 现在只保留右侧操作区（各页面 #actions 插槽：新建/视图切换/更多 等）。
// 各页面仍以 <PageHead back large> 包裹页面内容，多余 props 不再起作用，暂保留签名兼容。
</script>

<template>
  <div v-if="$slots.actions" class="page-head page-head-slim">
    <div class="head-actions"><slot name="actions" /></div>
  </div>
  <slot />
</template>
