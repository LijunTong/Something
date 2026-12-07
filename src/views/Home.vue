<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { NButton, NEmpty, NDrawer, NDrawerContent, useMessage } from 'naive-ui'
import { GridLayout, GridItem } from 'grid-layout-plus'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { useAppStore } from '@/stores/app'
import { cardView } from '@/composables/useCardViews'
import { CARD_META, useHomeCards, type CardKey } from '@/composables/useHomeCards'
import { CARD_SIZE, GAP_PX, MAX_H, ROW_PX, useHomeLayout } from '@/composables/useHomeLayout'
import { triggerHomeRefresh } from '@/composables/useHomeRefresh'
import CardSettingsPanel from '@/components/home/CardSettingsPanel.vue'
import MastheadWeather from '@/components/home/MastheadWeather.vue'
import '@/styles/home.css'
import '@/styles/cards.css'
import type { ScheduleRow, TodoRow } from '@/types/api'

const router = useRouter()
const message = useMessage()
const store = useAppStore()
const { shown, hiddenCount } = useHomeCards()
const showCards = ref(false)

/** 卡片坐标与尺寸：拖动/缩放交给 grid-layout-plus，结束回写设置里的 home.layout。 */
const { cols, gridItems, locked, onGridLayoutUpdated, moveBy, resizeBy, scheduleCommit } = useHomeLayout(shown)
const anyCard = computed(() => gridItems.value.length > 0)
const versionText = computed(() => store.runtime?.version ? '几件事 ' + store.runtime.version : '几件事 · 本地')

/** 拖动只从区块头开始；头里的按钮、菜单、输入框不触发拖动。 */
const NO_DRAG = 'button, a, input, textarea, select, [role="button"], .n-button, .n-switch, .n-checkbox'
function minH(key: string | number): number {
  return CARD_SIZE[key as CardKey].minH
}
function cellLabel(key: string | number): string {
  return CARD_META[key as CardKey].label + '卡片，方向键移动，Shift 加方向键调整大小'
}

/* ---------- 拖动结束后吞掉补发的 click，避免拖完卡片直接跳模块页 ---------- */
let pressAt: { x: number; y: number } | null = null
let pressedMoved = false
function onGridPointerDown(e: PointerEvent) {
  if (e.button !== 0) return
  pressAt = { x: e.clientX, y: e.clientY }
  pressedMoved = false
}
function onGridPointerMove(e: PointerEvent) {
  if (!pressAt) return
  if (!pressedMoved && (Math.abs(e.clientX - pressAt.x) > 6 || Math.abs(e.clientY - pressAt.y) > 6)) pressedMoved = true
}
function onGridClick(e: MouseEvent) {
  if (!pressedMoved) return
  pressedMoved = false
  pressAt = null
  e.stopPropagation()
  e.preventDefault()
}
function onGridPointerUp() {
  pressAt = null
}

/** 键盘：方向键移动、Shift+方向键改大小（库本身没有键盘支持） */
function onCellKey(e: KeyboardEvent, raw: string | number) {
  if (e.target !== e.currentTarget || locked.value) return
  if (e.key.indexOf('Arrow') !== 0) return
  e.preventDefault()
  const key = raw as CardKey
  if (e.shiftKey) {
    const dw = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0
    const dh = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0
    if (resizeBy(key, dw, dh)) scheduleCommit()
    return
  }
  const dir = e.key === 'ArrowLeft' ? 'left' : e.key === 'ArrowRight' ? 'right' : e.key === 'ArrowUp' ? 'up' : 'down'
  if (moveBy(key, dir)) scheduleCommit()
}

const WEEKS = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六']
const now = ref(new Date())
const updatedAt = ref('')
const scheduleCount = ref(0)
const todoPending = ref(0)
const nextTitle = ref('')
let clock: ReturnType<typeof setInterval> | null = null
let unsubscribe: (() => void) | null = null

const dateText = computed(() => {
  const d = now.value
  const p = (v: number) => String(v).padStart(2, '0')
  return d.getFullYear() + '.' + p(d.getMonth() + 1) + '.' + p(d.getDate()) + ' · ' + WEEKS[d.getDay()]
})
const greeting = computed(() => {
  const h = now.value.getHours()
  if (h < 5) return '夜深了'
  if (h < 11) return '早上好'
  if (h < 13) return '中午好'
  if (h < 18) return '下午好'
  return '晚上好'
})
const timeText = computed(() => {
  const d = now.value
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
})
const summary = computed(() => {
  if (!scheduleCount.value && !todoPending.value) return '今天还没有安排，先从快速添加开始。'
  const next = nextTitle.value ? '下一个是 ' + nextTitle.value + '。' : ''
  return '今天有 ' + scheduleCount.value + ' 个日程、' + todoPending.value + ' 项待办。' + next
})

function dayStart() {
  const d = new Date()
  d.setHours(0, 0, 0, 0)
  return d.getTime()
}

async function loadSummary() {
  if (!hasBridge()) return
  const from = dayStart()
  const [rows, todos] = await Promise.all([
    call(() => bridge().schedule.range({ from, to: from + 86400000 }), [] as ScheduleRow[]),
    call(() => bridge().todo.list({ onlyPending: true }), [] as TodoRow[])
  ])
  const schedules = Array.isArray(rows) ? rows : []
  const todoRows = Array.isArray(todos) ? todos : []
  const end = new Date()
  end.setHours(23, 59, 59, 999)
  scheduleCount.value = schedules.length
  todoPending.value = todoRows.filter((t) => !t.dueAt || t.dueAt <= end.getTime()).length
  const next = schedules.filter((r) => r.startAt > Date.now()).sort((a, b) => a.startAt - b.startAt)[0]
  nextTitle.value = next ? next.title : ''
}

let refreshPending = false
function refresh() {
  updatedAt.value = timeText.value
  if (refreshPending) return
  refreshPending = true
  requestAnimationFrame(() => {
    refreshPending = false
    if (document.hidden) return
    triggerHomeRefresh()
    void loadSummary()
  })
}

/** 广播 → 卡片映射：一次写库只重载对应的那张卡，避免全部卡片一起闪 */
const DOMAIN_CARD: Record<string, CardKey | undefined> = {
  todo: 'todo',
  schedule: 'schedule',
  pomodoro: 'pomodoro',
  feed: 'feed',
  mail: 'mail',
  notification: 'notice',
  weather: 'weather'
}

function manualRefresh() {
  refresh()
  void loadSummary()
  message.success('已刷新')
}

onMounted(() => {
  updatedAt.value = timeText.value
  void loadSummary()
  clock = setInterval(() => { now.value = new Date() }, 30000)
  if (hasBridge()) {
    unsubscribe = bridge().onDataChanged((p) => {
      if (!p || p.domain === 'settings') return
      updatedAt.value = timeText.value
      if (p.domain === 'schedule' || p.domain === 'todo') void loadSummary()
      const card = DOMAIN_CARD[p.domain]
      if (card) triggerHomeRefresh(card)
    })
  }
})
onBeforeUnmount(() => {
  if (clock) clearInterval(clock)
  if (unsubscribe) { unsubscribe(); unsubscribe = null }
})
</script>

<template>
  <div class="home-editorial home-instrument">
    <section class="inst-hd">
      <div class="inst-clock">{{ timeText }}</div>
      <div class="inst-meta">
        <div class="inst-date">{{ dateText }}</div>
        <h1>{{ greeting }}</h1>
        <p class="inst-sum">{{ summary }}</p>
      </div>
      <MastheadWeather v-if="shown('weather')" />
    </section>

    <section v-if="anyCard" class="home-grid-wrap inst-grid-wrap">
      <grid-layout
        class="home-grid inst-grid inst-board"
        :class="{ 'is-locked': locked }"
        :layout="gridItems"
        :col-num="cols"
        :row-height="ROW_PX"
        :margin="[GAP_PX, GAP_PX]"
        :is-draggable="!locked"
        :is-resizable="!locked"
        :auto-size="true"
        :vertical-compact="true"
        @pointerdown.capture="onGridPointerDown"
        @pointermove.capture="onGridPointerMove"
        @pointerup.capture="onGridPointerUp"
        @pointercancel.capture="onGridPointerUp"
        @click.capture="onGridClick"
        @layout-updated="onGridLayoutUpdated"
      >
        <grid-item
          v-for="cell in gridItems"
          :key="cell.i"
          :i="cell.i"
          :x="cell.x"
          :y="cell.y"
          :w="cell.w"
          :h="cell.h"
          :min-w="1"
          :max-w="cols"
          :min-h="minH(cell.i)"
          :max-h="MAX_H"
          drag-allow-from=".sec-h"
          :drag-ignore-from="NO_DRAG"
          :resize-ignore-from="NO_DRAG"
          :data-key="cell.i"
          tabindex="0"
          role="group"
          :aria-label="cellLabel(cell.i)"
          @keydown="onCellKey($event, cell.i)"
        >
          <component :is="cardView(cell.i)" />
        </grid-item>
      </grid-layout>
    </section>
    <div v-else class="card home-empty">
      <n-empty description="首页区块都被隐藏了">
        <n-button size="small" @click="showCards = true">打开卡片设置</n-button>
      </n-empty>
    </div>

    <div class="inst-status">
      <span><b>本机数据库</b> · 仅本地</span>
      <span>更新 {{ updatedAt || '—' }}</span>
      <span v-if="hiddenCount">已隐藏 {{ hiddenCount }} 区块</span>
      <span class="sp"></span>
      <button class="st-link" type="button" @click="router.push('/reports')">本周报告</button>
      <button class="st-link" type="button" @click="showCards = true">卡片设置</button>
      <button class="st-link" type="button" @click="manualRefresh">刷新</button>
      <span class="st-ver">{{ versionText }}</span>
    </div>

    <n-drawer v-model:show="showCards" :width="420" placement="right" :style="{ top: 'var(--topbar-h)', height: 'calc(100vh - var(--topbar-h))' }">
      <n-drawer-content title="卡片设置" closable :native-scrollbar="false">
        <CardSettingsPanel />
      </n-drawer-content>
    </n-drawer>
  </div>
</template>
