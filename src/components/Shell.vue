<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { NButton, NScrollbar } from 'naive-ui'
import { useAppStore } from '@/stores/app'
import { log } from '@/lib/logger'
import { bridge, call, hasBridge } from '@/lib/ipc'
import type { AppearanceSetting } from '@/types/api'
import Icons from './Icons.vue'
import BrandMark from './BrandMark.vue'
import NotifyHost from './NotifyHost.vue'
import SearchDialog from './SearchDialog.vue'
import SayingBar from './SayingBar.vue'
import { matchesCombo } from '@/lib/shortcut'

const route = useRoute()
const router = useRouter()
const store = useAppStore()

/**
 * 全屏专注（?immersive=1）：整个外壳退化为单栏。
 * 不能只靠番茄钟页的 .pm-focus 覆盖层——它在 .workspace 的层叠上下文里（z-index:1），
 * 永远压不过 .sidebar（z-index:2），左侧必然露出菜单。
 */
const immersive = computed(() => route.query.immersive === '1')

/** 模块页（当前 /todo）走「无左菜单」外壳：顶栏左侧换成品牌，内容区占满窗口 */
const bare = computed(() => route.meta.bare === true && !immersive.value)

/** 全局搜索弹窗：顶栏图标或 Ctrl/Cmd+K 唤起 */
const showSearch = ref(false)
function goNotice() {
  void router.push('/notice')
}

/** 快捷主题切换：浅色 → 深色 → 跟随系统 三态循环，不覆盖其它外观项 */
const isDark = computed(() => {
  const mode = store.themeMode
  if (mode === '深色') return true
  if (mode !== '跟随系统') return false
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false
  return window.matchMedia('(prefers-color-scheme: dark)').matches
})
const THEME_SEQ: Array<AppearanceSetting['theme']> = ['浅色', '深色', '跟随系统']
/** 当前档位的下一个档位（未知值按浅色处理） */
const nextTheme = computed<AppearanceSetting['theme']>(() => {
  const idx = THEME_SEQ.indexOf(store.themeMode)
  return THEME_SEQ[(idx < 0 ? 0 : idx + 1) % THEME_SEQ.length]
})
/** 图标表示当前档位：浅色=月亮（可切到深色）、深色=太阳、跟随系统=显示器 */
const themeIcon = computed(() => {
  if (store.themeMode === '跟随系统') return '#i-monitor'
  return isDark.value ? '#i-moon' : '#i-sun'
})
const themeTitle = computed(() => '主题：' + store.themeMode + '（点击切换到' + nextTheme.value + '）')
async function toggleTheme() {
  const base: AppearanceSetting = store.settings?.appearance ?? {
    theme: '浅色', accent: '#c4441d', font: '小', sidebarExpand: true
  }
  try {
    await store.saveSettings({ appearance: { ...base, theme: nextTheme.value } })
  } catch (e) {
    log.exception('shell.theme', e)
  }
}

/* ---------- 自绘标题栏：窗口按钮与最大化状态 ---------- */

/** macOS：窗口由系统提供原生红绿灯（Overlay 标题栏），不再渲染右侧自绘窗口按钮 */
const isMac = computed(() => store.runtime?.platform === 'darwin')

const maximized = ref(false)
let offMaximized: (() => void) | null = null
let offNavigate: (() => void) | null = null

function minimizeWindow() {
  if (!hasBridge()) return
  void call(() => bridge().window.minimize(), true)
}
async function toggleMaxWindow() {
  if (!hasBridge()) return
  const next = await call(() => bridge().window.toggleMaximize(), false)
  maximized.value = !!next
}
function closeWindow() {
  if (!hasBridge()) return
  void call(() => bridge().window.close(), true)
}

// 无边框窗口的双击最大化：旧版走 -webkit-app-region 由 Chromium 自带，WebView2 里
// 原生双击只会派发两组 mousedown/click（detail 恒为 1，不触发 dblclick），所以按间隔自己判定。
let lastTopbarDown = 0
function onTopbarDown(e: MouseEvent) {
  if (e.button !== 0) return
  // 顶栏右侧按钮区、每日一言以及可点击元素不参与，避免连点、双击复制被误判成双击标题栏
  if ((e.target as HTMLElement | null)?.closest('.top-actions, .top-saying-bar, a, button, input, select, textarea, [role="button"]')) return
  // macOS：Tauri 内建脚本对 data-tauri-drag-region 的直接点击在 mouseup 做双击缩放
  // （internal_toggle_maximize），这里再判一次会同一次双击触发两回、互相抵消，所以交给内建脚本。
  if (isMac.value) return
  const now = Date.now()
  if (now - lastTopbarDown < 380) {
    lastTopbarDown = 0
    void toggleMaxWindow()
    return
  }
  lastTopbarDown = now
}

function onGlobalKey(e: KeyboardEvent) {
  if (showSearch.value) return
  const combo = store.settings?.shortcuts?.search || 'Ctrl+K'
  if (!matchesCombo(e, combo)) return
  e.preventDefault()
  showSearch.value = true
}

onMounted(() => {
  window.addEventListener('keydown', onGlobalKey)
  if (!hasBridge()) return
  void call(() => bridge().window.isMaximized(), false).then((v) => { maximized.value = !!v })
  offMaximized = bridge().onWindowMaximized((v) => { maximized.value = v })
  // 托盘菜单跳转：主进程发路径，渲染层只做路由切换
  offNavigate = bridge().onNavigate((to) => { void router.push(to) })
})
/** 切页面时内容区回到顶部：外壳不再随页面重建，滚动位置得自己复位 */
const contentScroll = ref<{
  scrollTo: (o: { top: number; behavior?: string }) => void
  containerRef?: HTMLElement | null
} | null>(null)

/** n-scrollbar 的滚动容器：优先用实例暴露的 ref，取不到就按 DOM 找（版本差异兜底） */
function scrollContainer(): HTMLElement | null {
  return contentScroll.value?.containerRef ?? document.querySelector<HTMLElement>('main.content .n-scrollbar-container')
}

/**
 * 页面不做缓存，切走即卸载：内容区每次都从顶部开始，不再按路径记忆滚动位置。
 * 放在 Shell 里做，是因为滚动容器在这里。
 */
watch(
  () => route.path,
  () => {
    nextTick(() => {
      const apply = () => {
        const el = scrollContainer()
        if (el && el.scrollTop !== 0) el.scrollTop = 0
      }
      apply()
      // 页面内容刚插进来时高度可能还没定，下一帧再对齐一次
      requestAnimationFrame(apply)
    })
  }
)

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onGlobalKey)
  if (offMaximized) { offMaximized(); offMaximized = null }
  if (offNavigate) { offNavigate(); offNavigate = null }
})


</script>

<template>
  <Icons />
  <!-- 应用内通知浮层：订阅主进程 notify:event -->
  <NotifyHost />
  <div class="app-shell" :class="{ 'shell-immersive': immersive, 'shell-bare': bare, 'shell-macos': isMac, 'shell-dark-page': isDark && bare && (route.path === '/' || route.path === '/schedule' || route.path === '/todo' || route.path === '/projects' || route.path === '/pomodoro' || route.path === '/reports' || route.path === '/feed' || route.path === '/mail' || route.path === '/notice' || route.path === '/weather' || route.path === '/settings') }">

    <div class="workspace">
      <!-- data-tauri-drag-region：Tauri/WebView2 下靠该属性拖动无边框窗口；
           旧版下仍走 app.css 里的 -webkit-app-region，两套互不干扰 -->
      <header v-if="!immersive" class="topbar" :class="{ 'topbar-dark': isDark && bare && (route.path === '/' || route.path === '/schedule' || route.path === '/todo' || route.path === '/projects' || route.path === '/pomodoro' || route.path === '/reports' || route.path === '/feed' || route.path === '/mail' || route.path === '/notice' || route.path === '/weather' || route.path === '/settings') }" data-tauri-drag-region @mousedown="onTopbarDown">
        <!-- 每日一言：顶栏左侧，左键换一句 / 右键复制 / 悬停看出处与作者 -->
        <a v-if="bare" class="top-brand" href="#/" title="返回仪表盘" @click.prevent="router.push('/')">
          <span class="brand-mark"><BrandMark /></span>
          <span class="brand-text">几件事</span>
          <span class="top-brand-sub">本地</span>
        </a>
        <SayingBar v-else />
        <nav v-if="bare" class="top-nav" aria-label="主导航">
          <RouterLink to="/">工作台</RouterLink>
          <RouterLink to="/schedule">日程</RouterLink>
          <RouterLink to="/todo">待办</RouterLink>
          <RouterLink to="/projects">项目</RouterLink>
          <RouterLink to="/feed">信息流</RouterLink>
          <RouterLink to="/mail">邮件</RouterLink>
          <RouterLink to="/reports">周报</RouterLink>
        </nav>
        <div class="top-actions">
          <n-button class="win-btn" size="tiny" quaternary aria-label="搜索" title="搜索（Ctrl K）" @click="showSearch = true">
            <template #icon><svg viewBox="0 0 24 24"><use href="#i-search" /></svg></template>
          </n-button>
          <!-- 角标挂在按钮外层的定位盒上：放进 #icon 里会以图标为锚点，落不到按钮右上角 -->
          <span class="win-slot">
            <n-button class="win-btn" size="tiny" quaternary aria-label="通知" :title="store.noticeUnread ? '通知（' + store.noticeUnread + ' 条未读）' : '通知'" @click="goNotice">
              <template #icon><svg viewBox="0 0 24 24"><use href="#i-bell" /></svg></template>
            </n-button>
            <span v-if="store.noticeUnread" class="win-dot">{{ store.noticeUnread > 99 ? '99+' : store.noticeUnread }}</span>
          </span>
          <n-button class="win-btn" size="tiny" quaternary aria-label="设置" title="设置" @click="router.push('/settings')">
            <template #icon><svg viewBox="0 0 24 24"><use href="#i-gear" /></svg></template>
          </n-button>
          <n-button class="win-btn" size="tiny" quaternary :aria-label="themeTitle" :title="themeTitle" @click="toggleTheme">
            <template #icon><svg viewBox="0 0 24 24"><use :href="themeIcon" /></svg></template>
          </n-button>
          <!-- macOS 用系统原生红绿灯（左上角），这里只保留 Windows 的自绘窗口按钮 -->
          <div v-if="!isMac" class="win-controls">
            <n-button class="win-btn" size="tiny" quaternary aria-label="最小化" title="最小化" @click="minimizeWindow">
              <template #icon><svg viewBox="0 0 24 24"><use href="#i-win-min" /></svg></template>
            </n-button>
            <n-button class="win-btn" size="tiny" quaternary :aria-label="maximized ? '还原' : '最大化'" :title="maximized ? '还原' : '最大化'" @click="toggleMaxWindow">
              <template #icon><svg viewBox="0 0 24 24"><use :href="maximized ? '#i-win-restore' : '#i-win-max'" /></svg></template>
            </n-button>
            <n-button class="win-btn" size="tiny" quaternary type="error" aria-label="关闭" title="关闭" @click="closeWindow">
              <template #icon><svg viewBox="0 0 24 24"><use href="#i-win-close" /></svg></template>
            </n-button>
          </div>
        </div>
      </header>
      <main class="content">
        <n-scrollbar ref="contentScroll" style="height:100%">
          <div class="content-inner">
            <!-- 页头（标题/副标题/右侧操作）由页面自己的 PageHead 渲染，这里只留容器 -->
            <slot />
          </div>
        </n-scrollbar>
      </main>
    </div>
    <SearchDialog v-model:show="showSearch" />
  </div>
</template>
