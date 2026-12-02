<script setup lang="ts">
// 顶栏「每日一言」：左键复制，右键换一句，悬停看文章名与作者。
// 文案固定用「」包起来，和产品里引用原文的排版一致（见信息流阅读器）。
// 数据放在 useSaying 的模块级状态里：Shell 每个页面都会重建一次，挂载时不能重新取数。
import { computed, onMounted } from 'vue'
import { NButton, NTooltip, useMessage } from 'naive-ui'
import { useSaying } from '@/composables/useSaying'
import { log } from '@/lib/logger'

const message = useMessage()
const { item, loading, load } = useSaying()

/** 悬停提示：出处（文章名）+ 作者，缺哪个就省哪个 */
const tipText = computed(() => {
  const s = item.value
  if (!s) return ''
  return [s.source, s.author].filter(Boolean).join(' · ')
})

async function copy() {
  const s = item.value
  if (!s) return
  const text = `「${s.content}」${s.author ? `——${s.author}` : ''}`
  try {
    await navigator.clipboard.writeText(text)
    message.success('已复制每日一言')
  } catch (e) {
    message.error('复制失败')
    log.exception('shell.saying.copy', e)
  }
}

onMounted(() => {
  // 已经有句子就复用，只有第一次（或上次失败）才请求
  void load()
})
</script>

<template>
  <n-tooltip v-if="item" trigger="hover" placement="bottom-start" :delay="200">
    <template #trigger>
      <n-button
        class="top-saying"
        text
        size="tiny"
        :loading="loading"
        :title="''"
        aria-label="每日一言：左键复制，右键换一句"
        @click="copy"
        @contextmenu.prevent="load(true)"
        @mousedown.stop
      >
        「{{ item.content }}」
      </n-button>
    </template>
    {{ tipText }}
  </n-tooltip>
</template>

<style scoped>
/* 只放布局：颜色、字号交给 n-button 的 text 类型与主题变量。
   overflow/nowrap/ellipsis 是布局约束（长句不撑破 60px 顶栏），不属于外观令牌。 */
.top-saying {
  max-width: 46vw;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
</style>
