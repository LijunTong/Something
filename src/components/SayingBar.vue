<script setup lang="ts">
// 顶栏「每日一言」：左键复制，右键弹出菜单（复制 / 换一句），悬停看出处与作者。
// 文案固定用「」包起来，和产品里引用原文的排版一致（见信息流阅读器）。
// 数据放在 useSaying 的模块级状态里：Shell 每个页面都会重建一次，挂载时不能重新取数。
//
// 版式变体用 ?saying=1..5 预览（只在选型阶段使用，选定后删掉其余分支）：
//   1 现状（左对齐单行）  2 居中单行  3 居中 + 作者同排  4 标签胶囊  5 左对齐双行
import { computed, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import { NButton, NDropdown, NTag, NText, NTooltip, useMessage } from 'naive-ui'
import { useSaying } from '@/composables/useSaying'
import { log } from '@/lib/logger'

const message = useMessage()
const route = useRoute()
const { item, loading, load } = useSaying()

/** 选型预览用；正式版固定成选定的一档 */
const variant = computed(() => {
  const q = route.query.saying
  const n = typeof q === 'string' ? Number(q) : 0
  return n >= 1 && n <= 5 ? n : 1
})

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

/** 右键菜单：原生菜单已在 webview.rs 里关掉，这里自己给「复制 / 换一句」 */
const menuShow = ref(false)
const menuX = ref(0)
const menuY = ref(0)
const MENU = [
  { key: 'copy', label: '复制这一句' },
  { key: 'next', label: '换一句' }
]

function onContextMenu(e: MouseEvent) {
  e.preventDefault()
  menuX.value = e.clientX
  menuY.value = e.clientY
  menuShow.value = true
}

function onMenuSelect(key: string) {
  menuShow.value = false
  if (key === 'copy') void copy()
  else if (key === 'next') void load(true)
}

onMounted(() => {
  // 已经有句子就复用，只有第一次（或上次失败）才请求
  void load()
})
</script>

<template>
  <div
    v-if="item"
    class="top-saying-bar"
    :class="{ 'is-center': variant === 2 || variant === 3 }"
    aria-label="每日一言：左键复制，右键换一句"
    @contextmenu="onContextMenu"
  >
    <n-tooltip trigger="hover" placement="bottom-start" :delay="200" :disabled="menuShow">
      <template #trigger>
        <n-tag v-if="variant === 4" class="top-saying" size="small" round :bordered="false">
          「{{ item.content }}」
        </n-tag>
        <div v-else-if="variant === 5" class="top-saying is-stack">
          <n-text depth="2">「{{ item.content }}」</n-text>
          <n-text depth="3" :title="tipText">{{ tipText }}</n-text>
        </div>
        <div v-else-if="variant === 3" class="top-saying is-inline">
          <n-text depth="2">「{{ item.content }}」</n-text>
          <n-text depth="3" :title="tipText">{{ item.author ? `——${item.author}` : '' }}</n-text>
        </div>
        <div v-else class="top-saying" :class="{ 'is-muted': variant === 2 }">
          <n-text :depth="variant === 2 ? 3 : 2">「{{ item.content }}」</n-text>
        </div>
      </template>
      {{ tipText }}
    </n-tooltip>
    <n-dropdown
      trigger="manual"
      placement="bottom-start"
      :show="menuShow"
      :x="menuX"
      :y="menuY"
      :options="MENU"
      @select="onMenuSelect"
      @clickoutside="menuShow = false"
    />
  </div>
</template>

<style scoped>
/* 只放布局：颜色、字号交给 n-text / n-tag 的 depth 与主题变量。
   overflow/nowrap/ellipsis 是布局约束（长句不撑破 60px 顶栏），不属于外观令牌。 */
.top-saying {
  max-width: 46vw;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

/* 变体 2/3：整块绝对居中，不参与左侧 logo 的排布 */
.top-saying-bar.is-center {
  position: absolute;
  left: 50%;
  transform: translateX(-50%);
  max-width: 50vw;
}

/* 变体 5：两行（句子在上，出处在下） */
.top-saying.is-stack {
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 1px;
  max-width: 46vw;
}
.top-saying.is-stack > :last-child {
  font-size: var(--fs-11);
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

/* 变体 3：句子与作者同一行，作者略淡 */
.top-saying.is-inline {
  display: flex;
  align-items: baseline;
  gap: 8px;
}
.top-saying.is-inline > :last-child {
  font-size: var(--fs-11);
  white-space: nowrap;
}
</style>
