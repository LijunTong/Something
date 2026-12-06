<script setup lang="ts">
// 页头：返回钮（可选）+ 面包屑（可选）+ 标题 + 副标题 + 右侧操作区。
// 以前这段在 Shell 里，而 Shell 被每个页面各自包了一层；
// 现在外壳提到 App.vue（只挂一次），页头跟着页面走，切菜单只换这块 + 页面内容。
import { computed } from 'vue'
import { useRoute, useRouter } from 'vue-router'

const props = withDefaults(defineProps<{
  /** 是否显示左上角返回钮（模块页用，回首页） */
  back?: boolean
  /** 大标题档：模块页用 30px，普通页保持 21px */
  large?: boolean
  /** 返回目标，默认首页 */
  backTo?: string
  /** 覆盖标题；不传时取路由 meta.title */
  title?: string
}>(), { back: false, large: false, backTo: '/', title: '' })

const route = useRoute()
const router = useRouter()
const title = computed(() => props.title || (route.meta.title as string) || '几件事')

function goBack() {
  void router.push(props.backTo)
}
</script>

<template>
  <div class="page-head" :class="{ 'page-head-lg': large }">
    <div class="page-head-main">
      <button v-if="back" class="page-back" type="button" aria-label="返回首页" title="返回首页" @click="goBack">
        <svg viewBox="0 0 24 24"><use href="#i-back" /></svg>
      </button>
      <div class="page-head-text">
        <div v-if="$slots.crumb" class="page-crumb"><slot name="crumb" /></div>
        <h1>{{ title }}</h1>
        <p class="page-sub"><slot name="subtitle">数据保存在本机 SQLite 数据库</slot></p>
      </div>
    </div>
    <div v-if="$slots.actions" class="head-actions"><slot name="actions" /></div>
  </div>
  <slot />
</template>
