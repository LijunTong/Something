<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { NButton, NEmpty, NDrawer, NDrawerContent, useMessage } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { cardView } from '@/composables/useCardViews'
import { useHomeCards, type CardKey } from '@/composables/useHomeCards'
import { triggerHomeRefresh } from '@/composables/useHomeRefresh'
import CardSettingsPanel from '@/components/home/CardSettingsPanel.vue'
import MastheadWeather from '@/components/home/MastheadWeather.vue'
import '@/styles/home.css'
import '@/styles/cards.css'
import type { ScheduleRow, TodoRow } from '@/types/api'

const router = useRouter()
const message = useMessage()
const { shown, hiddenCount } = useHomeCards()
const showCards = ref(false)

/** 固定版面：顺序与设计稿一致；天气并进刊头，不再占独立区块。 */
const HOME_ORDER: CardKey[] = ['schedule', 'todo', 'feed', 'project', 'pomodoro', 'mail', 'notice']
const visibleKeys = computed(() => HOME_ORDER.filter((key) => shown(key)))
const anyCard = computed(() => visibleKeys.value.length > 0)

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
  return (d.getMonth() + 1) + ' 月 ' + d.getDate() + ' 日 · ' + WEEKS[d.getDay()]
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
    })
  }
})
onBeforeUnmount(() => {
  if (clock) clearInterval(clock)
  if (unsubscribe) { unsubscribe(); unsubscribe = null }
})
</script>

<template>
  <div class="home-editorial">
    <section class="masthead">
      <div class="clock">{{ timeText }}</div>
      <div class="mh-main">
        <h1 class="mh-date">
          <span>{{ dateText }}</span>
          <MastheadWeather v-if="shown('weather')" />
        </h1>
        <p class="mh-sum">{{ summary }}</p>
      </div>
      <div class="mh-actions">
        <button class="mh-link" type="button" @click="router.push('/reports')">本周报告</button>
        <button class="mh-link" type="button" @click="showCards = true">卡片设置</button>
        <button class="mh-link" type="button" @click="manualRefresh">刷新</button>
        <button class="b-btn" type="button" @click="router.push('/todo')">快速添加</button>
      </div>
    </section>

    <div v-if="anyCard" class="brief">
      <div v-for="key in visibleKeys" :key="key" :class="['bento-cell', 'ed-' + key]">
        <component :is="cardView(key)" />
      </div>
      <p v-if="hiddenCount" class="home-hidden">已隐藏 {{ hiddenCount }} 个区块 · 点右上「卡片设置」恢复</p>
    </div>
    <div v-else class="card home-empty">
      <n-empty description="首页区块都被隐藏了">
        <n-button size="small" @click="showCards = true">打开卡片设置</n-button>
      </n-empty>
    </div>

    <n-drawer v-model:show="showCards" :width="420" placement="right">
      <n-drawer-content title="卡片设置" closable :native-scrollbar="false">
        <CardSettingsPanel />
      </n-drawer-content>
    </n-drawer>
  </div>
</template>
