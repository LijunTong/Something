<script setup lang="ts">
// 顶栏「每日一言」：整块绝对居中，左键复制，右键弹自绘菜单（复制 / 换一句），悬停看出处与作者。
// 文案固定用「」包起来，和产品里引用原文的排版一致（见信息流阅读器）。
// 数据放在 useSaying 的模块级状态里：Shell 每个页面都会重建一次，挂载时不能重新取数。
// 原生右键菜单已在 src-tauri/src/webview.rs 里关掉（WebView2 宿主菜单，页面 preventDefault 关不掉）。
import { computed, onMounted, ref } from 'vue'
import { NDropdown, NText, NTooltip, useMessage } from 'naive-ui'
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

/** 兜底：WebView2 里窗口没有焦点时 Clipboard API 会直接拒绝，用 execCommand 再试一次 */
function legacyCopy(text: string): boolean {
  const ta = document.createElement('textarea')
  ta.value = text
  ta.setAttribute('readonly', '')
  ta.style.position = 'fixed'
  ta.style.top = '-1000px'
  document.body.appendChild(ta)
  ta.select()
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  ta.remove()
  return ok
}

async function copy() {
  const s = item.value
  if (!s) return
  const text = `「${s.content}」${s.author ? `——${s.author}` : ''}`
  try {
    await navigator.clipboard.writeText(text)
    message.success('已复制每日一言')
  } catch (e) {
    if (legacyCopy(text)) {
      message.success('已复制每日一言')
      return
    }
    message.error('复制失败')
    log.exception('shell.saying.copy', e)
  }
}

/** 右键菜单：原生菜单已关，这里自己给「复制 / 换一句」 */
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
    aria-label="每日一言：左键复制，右键换一句"
    @click="copy"
    @contextmenu="onContextMenu"
  >
    <n-tooltip trigger="hover" placement="bottom" :delay="200" :disabled="menuShow">
      <template #trigger>
        <div class="top-saying" :class="{ 'is-loading': loading }">
          <n-text depth="3">「{{ item.content }}」</n-text>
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
/* 只放布局：颜色、字号交给 n-text 的 depth 与主题变量。
   overflow/nowrap/ellipsis 是布局约束（长句不撑破 60px 顶栏），不属于外观令牌。 */
.top-saying-bar {
  position: absolute;
  left: 50%;
  transform: translateX(-50%);
  max-width: 50vw;
}

.top-saying {
  max-width: 50vw;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

/* 换句时给一点「正在取数」的视觉提示，不闪骨架 */
.top-saying.is-loading {
  opacity: 0.55;
}
</style>
