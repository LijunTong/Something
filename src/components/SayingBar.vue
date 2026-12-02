<script setup lang="ts">
// 顶栏「每日一言」：左键换一句，右键复制，悬停看文章名与作者。
// 文案固定用「」包起来，和产品里引用原文的排版一致（见信息流阅读器）。
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { NButton, NTooltip, useMessage } from 'naive-ui'
import { bridge, call } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { SayingItem } from '@/types/api'

const message = useMessage()
const item = ref<SayingItem | null>(null)
const loading = ref(false)
let alive = true

/** 悬停提示：出处（文章名）+ 作者，缺哪个就省哪个 */
const tipText = computed(() => {
  const s = item.value
  if (!s) return ''
  return [s.source, s.author].filter(Boolean).join(' · ')
})

async function load() {
  if (loading.value) return
  loading.value = true
  try {
    const next = await call(() => bridge().saying.random(), null as SayingItem | null)
    if (alive && next?.content) item.value = next
  } catch (e) {
    // 网络失败就保留上一句：顶栏不需要为一句装饰文案弹错误
    log.warn('shell.saying', '每日一言获取失败', e)
  } finally {
    loading.value = false
  }
}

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
  void load()
})
onBeforeUnmount(() => {
  alive = false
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
        aria-label="每日一言：左键换一句，右键复制"
        @click="load"
        @contextmenu.prevent="copy"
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
