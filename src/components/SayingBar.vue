<script setup lang="ts">
// 顶栏「每日一言」：整块绝对居中，左键复制，右键弹自绘菜单（复制 / 换一句），悬停看出处与作者。
// 文案固定用「」包起来，和产品里引用原文的排版一致（见信息流阅读器）。
// 数据放在 useSaying 的模块级状态里：Shell 每个页面都会重建一次，挂载时不能重新取数。
// 原生右键菜单已在 src-tauri/src/webview.rs 里关掉（WebView2 宿主菜单，页面 preventDefault 关不掉）。
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { NDropdown, NText, NTooltip, useMessage } from 'naive-ui'
import { useSaying } from '@/composables/useSaying'
import { log } from '@/lib/logger'

const message = useMessage()
const { item, load } = useSaying()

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

function openMenu(x: number, y: number) {
  menuX.value = x
  menuY.value = y
  menuShow.value = true
}

/** 右键菜单：contextmenu 会被拖拽区吞掉，所以右键按下就开；contextmenu 再兜一次（鼠标/触控板差异） */
function onRightDown(e: MouseEvent) {
  openMenu(e.clientX, e.clientY)
}

function onContextMenu(e: MouseEvent) {
  e.preventDefault()
  if (!menuShow.value) openMenu(e.clientX, e.clientY)
}

function onMenuSelect(key: string) {
  menuShow.value = false
  if (key === 'copy') void copy()
  else if (key === 'next') void load(true)
}

/** 失败重试：整条栏 v-if="item"，取不到时用户连右键菜单都点不到，只能自己再试一次 */
let retryTimer: ReturnType<typeof setTimeout> | null = null
function retryLater() {
  if (retryTimer) return
  retryTimer = setTimeout(() => {
    retryTimer = null
    if (item.value) return
    void load(true).then(() => { if (!item.value) retryLater() })
  }, 30_000)
}
/** 窗口重新获得焦点（网络多半已恢复）时补一次，不用干等重试定时器 */
function onFocus() {
  if (!item.value) void load(true)
}

onMounted(() => {
  // 已经有句子就复用，只有第一次（或上次失败）才请求
  void load().then(() => { if (!item.value) retryLater() })
  window.addEventListener('focus', onFocus)
})

onBeforeUnmount(() => {
  window.removeEventListener('focus', onFocus)
  if (retryTimer) { clearTimeout(retryTimer); retryTimer = null }
})
</script>

<template>
  <div
    v-if="item"
    class="top-saying-bar"
    aria-label="每日一言：左键复制，右键换一句"
    @click="copy"
    @contextmenu="onContextMenu"
    @mousedown.right.prevent="onRightDown"
  >
    <n-tooltip trigger="hover" placement="bottom" :delay="200" :disabled="menuShow">
      <template #trigger>
        <div class="top-saying">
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
/* 相对「整个窗体」居中：fixed 到视口（顶栏本身从侧栏 210px 起，absolute 只能居中在内容区）。
   app-region 与 Tauri 拖拽区互斥，否则右键会被窗口拖拽逻辑吞掉。 */
.top-saying-bar {
  position: fixed;
  top: 0;
  left: 50%;
  transform: translateX(-50%);
  height: 60px;
  display: flex;
  align-items: center;
  max-width: 44vw;
  -webkit-app-region: no-drag;
}

.top-saying {
  max-width: 50vw;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
</style>
