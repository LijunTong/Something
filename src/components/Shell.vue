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

const navAll = [
  { path: '/', label: '仪表盘', icon: 'i-grid' },
  { path: '/weather', label: '天气', icon: 'i-sun' },
  { path: '/schedule', label: '日程', icon: 'i-cal', badge: 'schedule' },
  { path: '/todo', label: '待办', icon: 'i-check', badge: 'todo' },
  { path: '/projects', label: '项目', icon: 'i-folder' },
  { path: '/pomodoro', label: '番茄钟', icon: 'i-timer' },
  { path: '/feed', label: '信息流', icon: 'i-rss', badge: 'feed' },
  { path: '/mail', label: '邮件', icon: 'i-mail', badge: 'mail' },
  { path: '/reports', label: '报告', icon: 'i-print' }
]

/** 「系统」分区：通知属于应用级入口，排在设置之前 */
const sysNav = [
  { path: '/notice', label: '通知', icon: 'i-bell', badge: 'notice' },
  { path: '/settings', label: '设置', icon: 'i-gear' }
]

/** 外观设置里的「始终展开 / 可折叠」：关闭后侧栏收为图标条 */
const sidebarExpand = computed(() => store.settings?.appearance?.sidebarExpand !== false)

/**
 * 全屏专注（?immersive=1）：整个外壳退化为单栏。
 * 不能只靠番茄钟页的 .pm-focus 覆盖层——它在 .workspace 的层叠上下文里（z-index:1），
 * 永远压不过 .sidebar（z-index:2），左侧必然露出菜单。
 */
const immersive = computed(() => route.query.immersive === '1')

/** 模块页（当前 /todo）走「无左菜单」外壳：顶栏左侧换成品牌，内容区占满窗口 */
const bare = computed(() => route.meta.bare === true && !immersive.value)

/** 侧栏折叠开关：与设置页「外观 › 侧边栏」同一个配置项，点哪边都同步 */
async function toggleSidebar() {
  const base: AppearanceSetting = store.settings?.appearance ?? {
    theme: '浅色', accent: '#c4441d', font: '中', sidebarExpand: true
  }
  try {
    await store.saveSettings({ appearance: { ...base, sidebarExpand: !sidebarExpand.value } })
  } catch (e) {
    log.exception('shell.sidebar', e)
  }
}
/** 侧栏底部的版本号：取主进程 app.getVersion()，浏览器预览没有 runtime 时显示未连接 */
const versionText = computed(() => (store.runtime && store.runtime.version ? 'v' + store.runtime.version : '未连接'))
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
    theme: '浅色', accent: '#c4441d', font: '中', sidebarExpand: true
  }
  try {
    await store.saveSettings({ appearance: { ...base, theme: nextTheme.value } })
  } catch (e) {
    log.exception('shell.theme', e)
  }
}

/* ---------- 自绘标题栏：窗口按钮与最大化状态 ---------- */
/** 顶栏右侧的本地同步时间：只标注「最近一次渲染」，不做真实网络同步计时 */
const nowTick = ref(new Date())
const syncText = computed(() => {
  const d = nowTick.value
  return '同步 ' + String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
})
let syncTimer: ReturnType<typeof setInterval> | null = null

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
  // 顶栏右侧按钮区与每日一言不参与，避免连点、双击复制被误判成双击标题栏
  if ((e.target as HTMLElement | null)?.closest('.top-actions, .top-saying-bar')) return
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
  syncTimer = setInterval(() => { nowTick.value = new Date() }, 60000)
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
 * 每个页面记住自己的滚动位置：缓存页（列表）回来时回到原位，
 * 新页面（没有记录）从顶部开始。放在 Shell 里做，是因为滚动容器在这里。
 */
const scrollTops = new Map<string, number>()
let lastPath = route.path
watch(
  () => route.path,
  (to) => {
    // 这里还在旧页面的渲染里（pre-flush），先记下当前页滚到哪
    const el = scrollContainer()
    if (el) scrollTops.set(lastPath, el.scrollTop)
    lastPath = to
    nextTick(() => {
      const top = scrollTops.get(to) ?? 0
      const apply = () => {
        const next = scrollContainer()
        if (next && Math.abs(next.scrollTop - top) > 1) next.scrollTop = top
      }
      apply()
      // 页面内容刚插回来时高度可能还没定，下一帧再对齐一次
      requestAnimationFrame(apply)
    })
  }
)

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onGlobalKey)
  if (syncTimer) { clearInterval(syncTimer); syncTimer = null }
  if (offMaximized) { offMaximized(); offMaximized = null }
  if (offNavigate) { offNavigate(); offNavigate = null }
})

function badgeOf(item: { badge?: string }): number {
  if (item.badge === 'todo') return store.pendingCount
  if (item.badge === 'feed') return store.feedUnread
  if (item.badge === 'notice') return store.noticeUnread
  if (item.badge === 'schedule') return store.scheduleToday
  if (item.badge === 'mail') return store.mailUnread
  return 0
}
</script>

<template>
  <Icons />
  <!-- 应用内通知浮层：订阅主进程 notify:event -->
  <NotifyHost />
  <div class="app-shell" :class="{ 'shell-compact': !sidebarExpand, 'shell-immersive': immersive, 'shell-bare': bare, 'shell-dark-page': isDark && bare && (route.path === '/' || route.path === '/schedule' || route.path === '/todo' || route.path === '/projects' || route.path === '/pomodoro' || route.path === '/reports' || route.path === '/feed' || route.path === '/mail' || route.path === '/notice' || route.path === '/weather' || route.path === '/settings') }">
    <aside v-if="!immersive && !bare" class="sidebar" aria-label="主导航">
      <div class="brand">
        <span class="brand-mark"><BrandMark /></span>
        <span class="brand-text">几件事</span>
      </div>
      <nav class="nav">
        <n-scrollbar style="height:100%">
          <div class="nav-inner">
            <a v-for="item in navAll" :key="item.path" class="nav-item" :class="{ active: route.path === item.path }" :href="'#' + item.path" :title="item.label">
              <svg><use :href="'#' + item.icon"/></svg><span>{{ item.label }}</span>
              <span v-if="badgeOf(item)" class="nav-count">{{ badgeOf(item) }}</span>
            </a>
            <div class="nav-section">系统</div>
            <a v-for="item in sysNav" :key="item.path" class="nav-item" :class="{ active: route.path === item.path }" :href="'#' + item.path" :title="item.label">
              <svg><use :href="'#' + item.icon"/></svg><span>{{ item.label }}</span>
              <span v-if="badgeOf(item)" class="nav-count">{{ badgeOf(item) }}</span>
            </a>
          </div>
        </n-scrollbar>
      </nav>
      <div class="sidebar-footer">
        <div class="local-status" :title="'本地存储正常'"><span class="status-dot"></span><span class="local-status-text">本地存储正常</span></div>
        <div class="sidebar-footnote sidebar-meta">
          <span class="sidebar-version" :title="store.runtime ? '版本 v' + store.runtime.version : '正在连接本地库'">{{ versionText }}</span>
          <n-button
            class="sidebar-toggle"
            size="tiny"
            quaternary
            circle
            :title="sidebarExpand ? '折叠侧边栏' : '展开侧边栏'"
            :aria-label="sidebarExpand ? '折叠侧边栏' : '展开侧边栏'"
            :aria-expanded="sidebarExpand"
            @click="toggleSidebar"
          >
            <template #icon>
              <svg viewBox="0 0 24 24"><use :href="sidebarExpand ? '#i-chev-l' : '#i-chev-r'" /></svg>
            </template>
          </n-button>
        </div>
      </div>
    </aside>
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
          <RouterLink to="/reports">周报</RouterLink>
        </nav>
        <div class="top-actions">
          <span v-if="bare" class="top-sync" title="数据保存在本机数据库"><i></i>{{ syncText }}</span>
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
          <button v-if="bare" class="top-new" type="button" title="新建待办" @click="router.push('/todo')">
            <svg viewBox="0 0 24 24"><use href="#i-plus" /></svg>新建
          </button>
          <div class="win-controls">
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
