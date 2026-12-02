<script setup lang="ts">
// 页头：标题 + 副标题 + 右侧操作区。
// 以前这段在 Shell 里，而 Shell 被每个页面各自包了一层；
// 现在外壳提到 App.vue（只挂一次），页头跟着页面走，切菜单只换这块 + 页面内容。
import { computed } from 'vue'
import { useRoute } from 'vue-router'

const route = useRoute()
const title = computed(() => (route.meta.title as string) || '几件事')
</script>

<template>
  <div class="page-head">
    <div>
      <h1>{{ title }}</h1>
      <p class="page-sub"><slot name="subtitle">数据保存在本机 SQLite 数据库</slot></p>
    </div>
    <div v-if="$slots.actions" class="head-actions"><slot name="actions" /></div>
  </div>
  <slot />
</template>
