<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { NConfigProvider, NLoadingBarProvider, NDialogProvider, NNotificationProvider, NMessageProvider, darkTheme, zhCN, dateZhCN, NAlert } from 'naive-ui'
import { useAppStore } from '@/stores/app'
import UpdateCenter from '@/components/UpdateCenter.vue'
import Shell from '@/components/Shell.vue'
import AppToastHost from '@/components/ui/AppToastHost.vue'
import { blendColor, buildOverrides, fontSizes, mixColor } from '@/theme/naive'
import { graphiteSkins } from '@/theme/graphite'

const store = useAppStore()

// 挂件窗口与主窗口共用同一份 index.html：更新弹窗/新版本通知只属于主窗体，
// 否则每个挂件窗口都会各查一次 GitHub 并各弹一条通知。widget.cjs 在 hash 里带 surface=widget。
const isWidgetSurface = /[?&]surface=widget/.test(window.location.hash)

/**
 * 需要保留现场（滚动位置 / 筛选条件 / 选中项）的列表页。
 * 仪表盘、天气、番茄钟、设置不进缓存：它们的定时器与数据在后台继续跑会更耗电，也没有「留在原位」的意义。
 */
const CACHED_PAGES = ['Feed', 'Mail', 'Notice', 'Todo', 'Projects', 'Reports', 'Schedule']

// 调试用：把最近一次运行时错误的完整信息显示在页面顶部。
// 定位完可删掉这段以及下方 template 里的 <n-alert>。
const lastError = ref<{ message: string; info?: string; stack?: string } | null>(null)
function showError(payload: { message: string; info?: string }) {
  if (lastError.value?.message === payload.message) return
  lastError.value = payload
  setTimeout(() => { lastError.value = null }, 12000)
}
// WebView2 的默认右键菜单（刷新、另存为、检查…）与应用无关，全局关掉；
// 输入框/可编辑区域保留，否则没法右键粘贴。
function suppressContextMenu(e: MouseEvent) {
  const el = e.target as HTMLElement | null
  if (el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName))) return
  e.preventDefault()
}
onMounted(() => {
  window.addEventListener('app:error', (e) => showError((e as CustomEvent).detail))
  window.addEventListener('contextmenu', suppressContextMenu)
})
onBeforeUnmount(() => {
  window.removeEventListener('contextmenu', suppressContextMenu)
})

// matchMedia 必须在 window 上以方法形式调用，否则 this 丢失会抛 Illegal invocation。
function systemPrefersDark(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false
  return window.matchMedia('(prefers-color-scheme: dark)').matches
}
const isDark = computed(() => store.themeMode === '深色' || (store.themeMode === '跟随系统' && systemPrefersDark()))
const accent = computed(() => {
  const a = store.settings?.appearance?.accent || '#d2a24c'
  // 旧默认（铁锈红 / 墨黑）迁移到方向 C 的琥珀；用户显式选过的其他颜色保持。
  return a === '#c4441d' || a === '#141414' ? '#d2a24c' : a
})
const overrides = computed(() => buildOverrides(store.themeMode, store.fontMode, isDark.value, accent.value))

/** 石墨页皮肤不经过 buildOverrides：固定结构 + 强调色派生的主色，字号档位仍要作用到 Naive 控件 */
const graphiteSkinsFor = computed(() => graphiteSkins(accent.value))
const graphiteOverrides = computed(() => {
  const base = isDark.value ? graphiteSkinsFor.value.dark : graphiteSkinsFor.value.light
  const fs = fontSizes[store.fontMode] ?? '15px'
  const n = Number.parseFloat(fs) || 15
  return {
    ...base,
    common: {
      ...base.common,
      fontSize: fs,
      fontSizeSmall: Math.max(12, n - 1) + 'px',
      fontSizeMedium: fs,
      fontSizeLarge: (n + 1) + 'px'
    }
  }
})

// 石墨控制台页面固定深色皮肤：顶栏、浮层、页面变量一起切，避免只黑一半
const route = useRoute()
const GRAPHITE_PATHS = ['/', '/schedule', '/todo', '/projects', '/pomodoro', '/reports', '/feed', '/mail', '/notice', '/weather', '/settings']
// 挂件窗口复用首页的仪表板卡片变体（.inst-board），皮肤必须和首页一致；
// /widget/<card> 不在白名单里时会退回「编辑式」皮肤，--surface-2/--border/--primary 全和首页对不上。
const isGraphite = computed(() => GRAPHITE_PATHS.includes(route.path) || route.path.startsWith('/widget/'))

// 把主题主色同步到 CSS 变量，供少量自写布局容器使用（AGENTS.md 2.3）
// 字号三档：Naive 组件由 common.fontSize 控制，页面排版用的是 tokens.css 的 --fs-* 令牌，
// 这里把令牌按比例同步缩放，保证「小/中/大」对整页正文同样生效（令牌值仍由主题层给出）。
// 「中」为默认档：正文 14px。小/大按同一比例缩放，保证任何页面都不会出现局部字号不跟手
const FONT_SCALE: Record<'小' | '中' | '大', number> = { 小: 0.92, 中: 1, 大: 1.1 }
const BASE_TOKENS: Record<string, number> = {
  '--fs-11': 12, '--fs-12': 13, '--fs-13': 14, '--fs-14': 15, '--fs-control': 13,
  '--fs-title': 22, '--fs-page': 28, '--fs-hero': 44
}

/**
 * 自写样式统一使用的调色板：主题（浅/深）与强调色都在这里映射成 CSS 变量。
 * 组件库外观由 Naive 的 themeOverrides 负责，这两者必须同步，页面才不会「只变一半」。
 */
function palette(dark: boolean, accent: string): Record<string, string> {
  const surface = dark ? '#171410' : '#fffaf3'
  const canvas = dark ? '#101216' : '#eeebe2'
  // 深色下主色需要「提亮」才能在本体灰蓝底上够对比；提亮后主色底上的文字改用深墨色
  const primary = dark ? blendColor(accent, 0.42) : blendColor(accent, -0.3)
  return {
    '--bg': canvas,
    '--surface': surface,
    '--surface-2': dark ? '#1d1914' : '#faf1e4',
    '--border': dark ? '#2a2722' : '#e9ddcb',
    '--border-soft': dark ? '#211f1b' : '#f1e7d8',
    '--border-strong': dark ? '#3a352d' : '#d8c8b2',
    '--text': dark ? '#ece7dd' : '#1b1610',
    '--text-2': dark ? '#cfc6b8' : '#4a4036',
    '--muted': dark ? '#a0968a' : '#6f6458',
    '--muted-2': dark ? '#736a5e' : '#a89a88',
    '--primary': primary,
    '--primary-2': dark ? blendColor(accent, 0.6) : '#e06a3f',
    '--primary-hover': dark ? blendColor(accent, 0.55) : '#a3381a',
    // 天气 Hero 用独立的深色渐变：深色下保持深底 + 白字，避免提亮主色导致对比度崩掉
    '--hero-from': dark ? mixColor('#101216', accent, 0.45) : accent,
    '--hero-to': dark ? mixColor('#101216', accent, 0.72) : '#e06a3f',
    '--on-hero': '#ffffff',
    '--primary-soft': mixColor(surface, primary, dark ? 0.34 : 0.2),
    '--primary-softer': mixColor(surface, primary, dark ? 0.16 : 0.08),
    // 深色下主色被提亮，主色底上的文字改用深墨色，保证对比度
    '--on-primary': dark ? '#171008' : '#fffaf4',
    '--switch-knob': '#ffffff',
    '--accent': dark ? '#fb923c' : '#c2410c',
    '--accent-soft': dark ? '#3a2412' : '#fff7ed',
    '--accent-border': dark ? '#7c2d12' : '#fed7aa',
    '--danger': dark ? '#f87171' : '#dc2626',
    '--ok': dark ? '#4ade80' : '#16a34a',
    '--ok-soft': dark ? '#123524' : '#dcfce7',
    '--chip': dark ? '#2a241c' : '#f1f5f9',
    // 待办四象限的格子底色：surface 混入语义色，深浅色与强调色切换时自动跟着变
    '--quad-1-bg': mixColor(surface, dark ? '#fb923c' : '#c2410c', dark ? 0.16 : 0.09),
    '--quad-2-bg': mixColor(surface, primary, dark ? 0.16 : 0.07),
    '--quad-3-bg': mixColor(surface, dark ? '#f87171' : '#dc2626', dark ? 0.12 : 0.055),
    '--quad-4-bg': dark ? '#221d17' : '#f6efe5',
    // 四象限卡片底色：只做极轻的一层同色提示，避免整屏四色卡片晃眼（区块底色承担分区识别）
    '--quad-1-card': mixColor(surface, dark ? '#fb923c' : '#c2410c', dark ? 0.08 : 0.025),
    '--quad-2-card': mixColor(surface, primary, dark ? 0.08 : 0.025),
    '--quad-3-card': mixColor(surface, dark ? '#f87171' : '#dc2626', dark ? 0.07 : 0.02),
    '--quad-4-card': mixColor(surface, dark ? '#a89a88' : '#8a7a66', dark ? 0.05 : 0.015),
    '--shadow-card': dark ? '0 1px 2px rgba(0,0,0,.4)' : '0 1px 2px rgba(0,0,0,.03)',
    '--shadow-hover': dark ? '0 2px 10px rgba(0,0,0,.45)' : '0 2px 8px rgba(196,68,29,.08)',
    '--overlay': dark ? 'rgba(8,6,4,.62)' : 'rgba(27,22,16,.38)',
    // 品牌标里的「白色面板」：浅色下是白卡，深色下换成深底，避免整枚标在深色里发光
    '--brand-plate': dark ? '#1d1914' : '#ffffff',
    // 侧栏品牌标的容器：白/深底 + 品牌色柔和投影（见 styles/app.css .brand-mark 注释）
    '--brand-shadow-1': mixColor(surface, primary, dark ? 0.4 : 0.2),
    '--brand-shadow-2': mixColor(surface, primary, dark ? 0.34 : 0.16),
    '--toast-bg': dark ? '#0b1220' : '#1f2937',
    '--toast-text': '#ffffff',
    '--focus-bg': '#0b1220'
  }
}

/**
 * 设计系统 A「纸白 + 墨黑」：中性纸面、1px 细线、无卡片阴影。
 * 与暖纸版 palette() 并存，切换时只改 rootVars 的取值来源。
 * 强调色只影响主色派生：浅色直接用，深色提亮后配深墨字。
 */
function editorialPalette(dark: boolean, accent: string): Record<string, string> {
  const surface = dark ? '#141517' : '#fbfaf7'
  const canvas = dark ? '#0b0c0d' : '#f2f1ec'
  const primary = dark ? mixColor('#f1f0ea', accent, 0.72) : accent
  const line = dark ? '#26282b' : '#dedcd4'
  const soft = dark ? '#1e2023' : '#e8e6df'
  return {
    '--bg': canvas,
    '--surface': surface,
    '--surface-2': dark ? '#1a1c1f' : '#ebe9e2',
    '--border': line,
    '--border-soft': soft,
    '--border-strong': dark ? '#3a3d40' : '#c9c7bf',
    '--text': dark ? '#f1f0ea' : '#141414',
    '--text-2': dark ? '#c9c8c2' : '#3d3d3a',
    '--muted': dark ? '#9a9a93' : '#6b6b66',
    '--muted-2': dark ? '#6e6f6a' : '#9a9a93',
    '--primary': primary,
    '--primary-2': dark ? mixColor('#f1f0ea', accent, 0.86) : mixColor(accent, '#141414', 0.16),
    '--primary-hover': dark ? mixColor('#ffffff', accent, 0.88) : mixColor(accent, '#000000', 0.18),
    '--hero-from': dark ? '#1a1c1f' : '#141414',
    '--hero-to': dark ? '#26282b' : '#2b2b28',
    '--on-hero': dark ? '#f1f0ea' : '#f7f6f1',
    '--primary-soft': mixColor(surface, primary, dark ? 0.26 : 0.1),
    '--primary-softer': mixColor(surface, primary, dark ? 0.12 : 0.05),
    '--on-primary': dark ? '#141414' : '#ffffff',
    '--switch-knob': dark ? '#141414' : '#ffffff',
    '--accent': dark ? '#f5b544' : '#b45309',
    '--accent-soft': dark ? '#2c2415' : '#fdf3e3',
    '--accent-border': dark ? '#5f4a1e' : '#f0d9ae',
    '--danger': dark ? '#ff8a7a' : '#b42318',
    '--ok': dark ? '#5bd18a' : '#1f7a3f',
    '--ok-soft': dark ? '#12291c' : '#e7f4ec',
    '--chip': dark ? '#1c1e21' : '#e9e7e0',
    '--quad-1-bg': mixColor(surface, dark ? '#f5b544' : '#b45309', dark ? 0.1 : 0.045),
    '--quad-2-bg': mixColor(surface, primary, dark ? 0.1 : 0.04),
    '--quad-3-bg': mixColor(surface, dark ? '#ff8a7a' : '#b42318', dark ? 0.08 : 0.035),
    '--quad-4-bg': dark ? '#17181a' : '#ecebe5',
    '--quad-1-card': mixColor(surface, dark ? '#f5b544' : '#b45309', 0.02),
    '--quad-2-card': mixColor(surface, primary, 0.02),
    '--quad-3-card': mixColor(surface, dark ? '#ff8a7a' : '#b42318', 0.015),
    '--quad-4-card': mixColor(surface, dark ? '#6e6f6a' : '#9a9a93', 0.012),
    '--shadow-card': dark ? '0 1px 0 rgba(0,0,0,.5)' : '0 1px 0 rgba(20,20,20,.04)',
    '--shadow-hover': dark ? '0 2px 0 rgba(0,0,0,.55)' : '0 2px 0 rgba(20,20,20,.08)',
    '--overlay': dark ? 'rgba(5,6,7,.62)' : 'rgba(20,20,20,.38)',
    '--brand-plate': dark ? '#1a1c1f' : '#ffffff',
    '--brand-shadow-1': mixColor(surface, primary, dark ? 0.18 : 0.08),
    '--brand-shadow-2': mixColor(surface, primary, dark ? 0.14 : 0.06),
    '--toast-bg': dark ? '#f1f0ea' : '#141414',
    '--toast-text': dark ? '#141414' : '#f7f6f1',
    '--focus-bg': dark ? '#f1f0ea' : '#141414'
  }
}

/**
 * 变量写到 <html>：n-modal / n-dropdown / n-message 等会传送到 body 下，
 * 只挂在内层容器上会导致这些浮层读不到深色/强调色变量（表现为弹窗里出现浅色块）。
 */
/**
 * 石墨控制台皮肤。用于日程、待办、项目、番茄、周报、信息流、邮件、通知、天气、设置。
 * 只给自写 CSS 用；Naive 组件由 graphiteSkins 同步，两者取值保持一致。
 * 主色与同族色全部从强调色派生（设置里换强调色即时生效）；
 * 「提醒/到期」语义色 --accent 保持琥珀系语义，不随强调色变。
 */
function graphitePalette(dark: boolean, accent: string): Record<string, string> {
  const lightPrimary = blendColor(accent, -0.42)
  if (!dark) {
    return {
      '--bg': '#eeece4',
      '--surface': '#faf9f4',
      '--surface-2': '#efede5',
      '--surface-3': '#e6e3da',
      '--border': '#dedbd2',
      '--border-soft': '#e8e5dd',
      '--border-strong': '#c6c2b7',
      '--text': '#1a1a17',
      '--text-2': '#4a4a44',
      '--muted': '#6d6d66',
      '--muted-2': '#93938a',
      '--faint': '#a5a59b',
      '--primary': lightPrimary,
      '--primary-2': blendColor(lightPrimary, 0.18),
      '--primary-hover': blendColor(lightPrimary, -0.25),
      '--primary-soft': mixColor('#faf9f4', lightPrimary, 0.14),
      '--primary-softer': mixColor('#faf9f4', lightPrimary, 0.07),
      '--on-primary': '#fffaf1',
      '--hero-from': mixColor('#faf9f4', lightPrimary, 0.14),
      '--hero-to': mixColor('#faf9f4', lightPrimary, 0.3),
      '--on-hero': '#1a1a17',
      '--accent': '#a86100',
      '--accent-soft': mixColor('#faf9f4', '#a86100', 0.12),
      '--accent-border': mixColor('#faf9f4', '#a86100', 0.3),
      '--danger': '#a8342a',
      '--ok': '#3f6b52',
      '--ok-soft': '#e4f1e0',
      '--chip': '#ebe9e2',
      '--quad-1-bg': '#f6f4ee',
      '--quad-2-bg': '#f6f4ee',
      '--quad-3-bg': '#f6f4ee',
      '--quad-4-bg': '#f6f4ee',
      '--quad-1-card': '#faf9f4',
      '--quad-2-card': '#faf9f4',
      '--quad-3-card': '#faf9f4',
      '--quad-4-card': '#faf9f4',
      '--shadow-card': '0 1px 2px rgba(0,0,0,.05)',
      '--shadow-hover': '0 2px 8px rgba(0,0,0,.08)',
      '--overlay': 'rgba(23,24,26,.35)',
      '--brand-plate': '#ffffff',
      '--brand-shadow-1': '#efe3ce',
      '--brand-shadow-2': '#e3d2b4',
      '--toast-bg': '#1c1e1c',
      '--toast-text': '#f4f4ee',
      '--focus-bg': '#f8f2e6'
    }
  }
  return {
    '--bg': '#111317',
    '--surface': '#171a1f',
    '--surface-2': '#1c2026',
    '--surface-3': '#22262c',
    '--border': '#22262c',
    '--border-soft': '#1e2127',
    '--border-strong': '#363b43',
    '--text': '#e6e3dc',
    '--text-2': '#c9c6bf',
    '--muted': '#9a9b95',
    '--muted-2': '#7f827d',
    '--faint': '#6d706b',
    '--primary': accent,
    '--primary-2': blendColor(accent, 0.3),
    '--primary-hover': blendColor(accent, -0.2),
    '--primary-soft': mixColor('#171a1f', accent, 0.14),
    '--primary-softer': mixColor('#171a1f', accent, 0.07),
    '--on-primary': '#171410',
    '--hero-from': '#241f16',
    '--hero-to': '#15130f',
    '--on-hero': '#efe6d4',
    '--accent': '#d2a24c',
    '--accent-soft': mixColor('#1c2026', '#d2a24c', 0.1),
    '--accent-border': mixColor('#1c2026', '#d2a24c', 0.35),
    '--danger': '#d47a6b',
    '--ok': '#7fa98b',
    '--ok-soft': '#1a241e',
    '--chip': '#1c2026',
    '--quad-1-bg': '#171a1f',
    '--quad-2-bg': '#171a1f',
    '--quad-3-bg': '#171a1f',
    '--quad-4-bg': '#171a1f',
    '--quad-1-card': '#171a1f',
    '--quad-2-card': '#171a1f',
    '--quad-3-card': '#171a1f',
    '--quad-4-card': '#171a1f',
    '--shadow-card': 'none',
    '--shadow-hover': 'none',
    '--overlay': 'rgba(5,6,8,.62)',
    '--brand-plate': '#1c2026',
    '--brand-shadow-1': '#241f16',
    '--brand-shadow-2': '#1a1610',
    '--toast-bg': '#1c2026',
    '--toast-text': '#e6e3dc',
    '--focus-bg': '#1b1710'
  }
}

function applyRootVars(vars: Record<string, string>) {
  const el = document.documentElement
  el.dataset.theme = isDark.value ? 'dark' : 'light'
  Object.keys(vars).forEach((k) => el.style.setProperty(k, vars[k]))
}

const rootVars = computed(() => {
  const scale = FONT_SCALE[store.fontMode] ?? 1
  const base = isGraphite.value
    ? graphitePalette(isDark.value, accent.value)
    : editorialPalette(isDark.value, accent.value)
  const vars: Record<string, string> = {
    ...base,
    // 挂件窗口要一块不透明底色（窗口是 transparent 的），但 tokens.css 里的
    // --surface-solid 只有深色兜底值，浅色主题下挂件会整块发黑；跟随皮肤 surface 走。
    '--surface-solid': base['--surface'] ?? '#171a1f',
    '--app-primary': isGraphite.value
      ? (isDark.value ? accent.value : blendColor(accent.value, -0.42))
      : overrides.value.common?.primaryColor || accent.value,
    '--app-primary-soft': isGraphite.value
      ? (isDark.value ? blendColor(accent.value, 0.3) : blendColor(accent.value, -0.25))
      : overrides.value.common?.primaryColorHover || '#14b8a6'
  }
  for (const key of Object.keys(BASE_TOKENS)) {
    vars[key] = (BASE_TOKENS[key] * scale).toFixed(1).replace(/\.0$/, '') + 'px'
  }
  return vars
})

watch(rootVars, (v) => applyRootVars(v), { immediate: true })

/**
 * 主题在数据库里，index.html 的首帧兜底拿不到；这里落一份到 localStorage，
 * 让下次启动在挂载前就能画出正确的深浅底色（否则深色用户先闪一下白屏）。
 */
watch(isDark, (dark) => {
  document.documentElement.setAttribute('data-theme', dark ? 'dark' : 'light')
  try { localStorage.setItem('tk.theme', dark ? 'dark' : 'light') } catch { /* 存储被禁用时忽略 */ }
}, { immediate: true })
/**
 * 强调色同理落一份：index.html 的壳形首帧用 --boot-accent 画品牌标与加载细线，
 * 主题色一变就跟着变，免得首帧与真界面撞色。
 */
watch(accent, (color) => {
  try { localStorage.setItem('tk.accent', color) } catch { /* 存储被禁用时忽略 */ }
}, { immediate: true })
onBeforeUnmount(() => {
  const el = document.documentElement
  Object.keys(rootVars.value).forEach((k) => el.style.removeProperty(k))
})
</script>

<template>
  <div style="display:contents">
  <n-config-provider :theme="isDark ? darkTheme : null" :theme-overrides="isGraphite ? graphiteOverrides : overrides" :locale="zhCN" :date-locale="dateZhCN">
    <n-loading-bar-provider>
      <n-dialog-provider>
        <n-notification-provider>
          <n-message-provider>
            <!-- 数据没就绪前什么都不渲染：这段时间由 index.html 的首帧骨架（#boot）盖住，
                 比「先渲染一个骨架组件、再被真界面顶掉」更稳（后者要等懒加载的页面组件）。 -->
            <template v-if="store.ready">
              <n-alert v-if="lastError" type="error" closable style="position:fixed;left:50%;top:12px;transform:translateX(-50%);z-index:9999;max-width:720px" @close="lastError = null">
                <div style="font-weight:600">{{ lastError.message }}</div>
                <div v-if="lastError.info" style="font-size:12px;margin-top:4px">{{ lastError.info }}</div>
              </n-alert>
              <div v-if="store.error" class="boot-error">{{ store.error }}</div>
              <!-- 外壳（侧栏 + 顶栏 + 内容容器）只在这里挂一次：
                   以前每个视图各自包一层 <Shell>，切菜单会整块重建，每日一言、侧栏、顶栏都跟着重来 -->
              <Shell v-if="!isWidgetSurface">
                <router-view v-slot="{ Component }">
                  <!-- 列表页缓存：切走再回来保留滚动位置、筛选条件与已选中的条目。
                       组件名取自 <script setup> 的文件名（Feed/Mail/…），名字对不上就不会被缓存。 -->
                  <KeepAlive :include="CACHED_PAGES" :max="8">
                    <component :is="Component" />
                  </KeepAlive>
                </router-view>
              </Shell>
              <router-view v-else />
              <!-- 全局更新弹窗：设置页按钮与启动通知复用这一个实例，挂件窗口不挂 -->
              <UpdateCenter v-if="!isWidgetSurface" />
              <!-- 自写组件的全局提示栈：与 Naive 的 message 并存，页面可逐步迁移 -->
              <AppToastHost />
            </template>
          </n-message-provider>
        </n-notification-provider>
      </n-dialog-provider>
    </n-loading-bar-provider>
  </n-config-provider>
  </div>
</template>

<style>
.boot-error { position: fixed; left: 50%; top: 16px; transform: translateX(-50%); z-index: 9999; padding: 8px 16px; border-radius: 8px; background: #fef2f2; color: #b91c1c; font-size: 12px; }
</style>

