<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useMessage, NButton, NProgress, NSelect, NTag, NEmpty, NModal, NInputNumber, NRadioGroup, NRadio, NForm, NFormItem } from 'naive-ui'
import { useAppStore } from '@/stores/app'
import PageHead from '@/components/PageHead.vue'
import { call, bridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { isTypingTarget, matchesCombo } from '@/lib/shortcut'
import type { PomodoroState, PomodoroStats, PomodoroConfig, PomodoroSessionRow } from '@/types/api'
import '@/styles/pomodoro.css'

const store = useAppStore()
const message = useMessage()
const route = useRoute()
const router = useRouter()

const st = ref<PomodoroState>({ phase: 'idle', remainSec: 1500, round: 1, taskId: null, endsAt: null, plannedSec: 1500 })
const cfg = ref<PomodoroConfig>({ focusMin: 25, shortMin: 5, longMin: 15, longEvery: 4, goal: 4 })
const stats = ref<PomodoroStats>({ sessions: [], count: 0, minutes: 0, interrupted: 0, rate: 0 })
const week = ref<Array<{ date: number; minutes: number; count: number }>>([])
const showAbandon = ref(false)
const abandonReason = ref('接电话')
/** 卡片「全屏专注」直接带着 ?immersive=1 进来，初值就要是开着的 */
const focusMode = ref(route.query.immersive === '1')
const showFinish = ref(false)
const showSettings = ref(false)
const cfgDraft = ref<Partial<PomodoroConfig>>({})
const showTaskPicker = ref(false)
const taskPickerValue = ref<string | null>(null)
let timer: number | null = null
let ticker: number | null = null

const phaseLabel = computed(() => {
  if (st.value.phase === 'running') return '专注中'
  if (st.value.phase === 'paused') return '已暂停'
  if (st.value.phase === 'break') return '休息中'
  return '待开始'
})
const remainText = computed(() => {
  const s = Math.max(0, st.value.remainSec)
  return String(Math.floor(s / 60)).padStart(2, '0') + ':' + String(s % 60).padStart(2, '0')
})
// 原型里的「距离结束还有 X 分 Y 秒」
const capText = computed(() => '距离结束还有 ' + Math.floor(st.value.remainSec / 60) + ' 分 ' + (st.value.remainSec % 60) + ' 秒')

const progress = computed(() => {
  const total = st.value.plannedSec || cfg.value.focusMin * 60
  if (!total) return 0
  return Math.min(100, Math.max(0, Math.round((1 - st.value.remainSec / total) * 100)))
})
const taskTitle = computed(() => {
  const t = store.todos.find((x) => x.id === st.value.taskId)
  return t ? t.title : '未绑定任务'
})
const taskOptions = computed(() => store.todos.filter((t) => t.status !== '已完成').map((t) => ({ label: t.title, value: t.id })))
const weekMax = computed(() => Math.max(1, ...week.value.map((d) => d.minutes)))

async function loadAll() {
  st.value = await call(() => bridge().pomodoro.state(), { phase: 'idle', remainSec: 1500, round: 1, taskId: null, endsAt: null, plannedSec: 1500 } as PomodoroState)
  cfg.value = await call(() => bridge().pomodoro.config(), { focusMin: 25, shortMin: 5, longMin: 15, longEvery: 4, goal: 4 } as PomodoroConfig)
  stats.value = await call(() => bridge().pomodoro.stats({}), { sessions: [], count: 0, minutes: 0, interrupted: 0, rate: 0 } as PomodoroStats)
  week.value = await call(() => bridge().pomodoro.weekStats(), [] as Array<{ date: number; minutes: number; count: number }>)
}

async function refreshState() {
  // 浏览器预览或桥缺失时 tick 不存在，不能因此抛出未处理的 rejection
  if (!bridge() || !bridge().pomodoro || typeof bridge().pomodoro.tick !== 'function') return
  try {
    const next = await call(() => bridge().pomodoro.tick(), st.value)
    if (next.phase !== st.value.phase) await loadAll()
    else st.value = next
  } catch (e) {
    log.exception('pomodoro.refreshState', e)
  }
}

async function start() {
  try { st.value = await call(() => bridge().pomodoro.start({}), st.value) ; void loadAll(); message.success('开始专注') }
  catch (e) { message.error((e as Error).message) }
}
async function pause() { st.value = await call(() => bridge().pomodoro.pause(), st.value); message.info('已暂停') }
async function resume() { st.value = await call(() => bridge().pomodoro.resume(), st.value); message.success('继续专注') }
async function complete() { st.value = await call(() => bridge().pomodoro.complete(), st.value); await loadAll(); message.success('番茄完成，休息一下') }
async function skipBreak() { st.value = await call(() => bridge().pomodoro.skipBreak(), st.value); message.info('已跳过休息') }
/** 退出全屏：只收覆盖层与系统全屏，番茄计时继续；要中断本轮用「放弃」。 */
function exitFocus() { focusMode.value = false }
async function abandon() {
  const next = await call(() => bridge().pomodoro.abandon({ reason: abandonReason.value }), st.value)
  st.value = next
  showAbandon.value = false
  focusMode.value = false
  await loadAll()
  message.warning('已记录中断')
}
async function bindTask(v: string | null) {
  try {
    st.value = await call(() => bridge().pomodoro.setTask({ taskId: v }), st.value)
    showTaskPicker.value = false
    message.success(v ? '已绑定任务' : '已取消绑定')
  } catch (e) {
    log.exception('pomodoro.bindTask', e)
    message.error((e as Error).message)
  }
}

/** 快捷键：F 开始 / 暂停 / 继续（组合键可在设置里改） */
function toggleFocus() {
  if (st.value.phase === 'running') void pause()
  else if (st.value.phase === 'paused') void resume()
  else void start()
}

function onShortcut(e: KeyboardEvent) {
  if (isTypingTarget(e.target)) return
  if (showAbandon.value || showSettings.value || showTaskPicker.value || showFinish.value || focusMode.value) return
  if (!matchesCombo(e, store.settings?.shortcuts?.focus || 'F')) return
  e.preventDefault()
  toggleFocus()
}

function openTaskPicker() {
  taskPickerValue.value = st.value.taskId
  showTaskPicker.value = true
}
function openSettings() {
  cfgDraft.value = { ...cfg.value }
  showSettings.value = true
}

async function saveCfg(patch: Partial<PomodoroConfig>) {
  try {
    cfg.value = await call(() => bridge().pomodoro.saveConfig(patch), cfg.value)
    showSettings.value = false
    message.success('已保存')
  } catch (e) {
    log.exception('pomodoro.saveCfg', e)
    message.error((e as Error).message)
  }
}

// 番茄完成进入休息时弹出结束提示（原型中的「结束提示」状态）
watch(() => st.value.phase, (now, prev) => {
  if (now === 'break' && prev === 'running') showFinish.value = true
})

let offData: (() => void) | null = null
onMounted(() => {
  void loadAll()
  window.addEventListener('keydown', onShortcut)
  // 绑定的任务在别的页面被勾选完成后，主进程会把番茄钟收尾，这里跟着重画
  offData = bridge().onDataChanged(function (p: { domain?: string }) {
    if (p && p.domain === 'pomodoro') void loadAll()
  })
  // 计时以主进程为准：每秒同步一次剩余时间，到点由 tick() 推进到休息或待开始
  timer = window.setInterval(function () { void refreshState() }, 1000)
})
onUnmounted(() => window.removeEventListener('keydown', onShortcut))
onUnmounted(() => { if (offData) offData() })
onUnmounted(() => { if (timer) clearInterval(timer); if (ticker) clearInterval(ticker) })

// —— 全屏专注：切系统级全屏。.pm-focus 只是渲染层覆盖层，窗口本身还得真全屏 ——
async function setSystemFullScreen(on: boolean) {
  await call(() => bridge().window.setFullScreen({ on }), false)
}
/**
 * 焦点态写回地址栏：Shell 读 ?immersive=1 才不渲染侧栏。
 * 同步窗口全屏 + 同步 query，两件事必须一起做，否则会出现「窗口全屏但菜单还在」。
 */
watch(focusMode, function (on) {
  void setSystemFullScreen(on)
  const has = route.query.immersive === '1'
  if (on === has) return
  const q = { ...route.query }
  if (on) q.immersive = '1'
  else delete q.immersive
  void router.replace({ query: q })
}, { immediate: true })

// 地址栏/前进后退改了 query 时，覆盖层跟着同步
watch(
  () => route.query.immersive,
  function (v) {
    const on = v === '1'
    if (on !== focusMode.value) focusMode.value = on
  }
)
// 全屏时按 Esc 退出：退出覆盖层，watch 会把窗口也还原
function onFocusKeydown(e: KeyboardEvent) {
  if (!focusMode.value) return
  if (e.key === 'Escape') { e.preventDefault(); focusMode.value = false }
}
onMounted(() => window.addEventListener('keydown', onFocusKeydown))
onUnmounted(() => {
  window.removeEventListener('keydown', onFocusKeydown)
  // 离开页面时别把手动全屏留成孤儿状态
  if (focusMode.value) void setSystemFullScreen(false)
})
</script>

<template>
  <div class="pm-page pm-graphite">
  <PageHead back large>
    <template #crumb><RouterLink to="/">首页</RouterLink><span class="sl">/</span><span>{{ $route.meta.title }}</span></template>
    <template #subtitle>今日已完成 {{ stats.count }} 个番茄 · 专注 {{ Math.floor(stats.minutes / 60) }} 小时 {{ stats.minutes % 60 }} 分</template>
    <template #actions>
      <n-button size="medium" @click="focusMode = true">全屏专注模式</n-button>
      <n-button size="medium" quaternary @click="openSettings">设置</n-button>
    </template>

    <div class="pm-layout">
      <section class="pm-timer">
        <n-tag :type="st.phase === 'running' ? 'success' : st.phase === 'break' ? 'info' : 'default'" size="small">{{ phaseLabel }}</n-tag>
        <div class="pm-ring-wrap">
          <n-progress type="circle" status="info" :percentage="progress" :stroke-width="8" :show-indicator="false" style="width:300px;height:300px" />
          <div class="pm-ring-center">
            <span class="pm-time-text">{{ remainText }}</span>
            <span class="pm-cap-text muted-text">{{ capText }}</span>
          </div>
        </div>
        <div class="pm-task-row">
          <span class="pm-task-label">当前任务：</span>
          <strong :title="taskTitle">{{ taskTitle }}</strong>
          <n-button size="tiny" quaternary @click="openTaskPicker">切换任务</n-button>
        </div>
        <div class="pm-dots">
          <i v-for="n in cfg.goal" :key="n" class="pm-dot" :class="{ on: n <= st.round }"></i>
          <span>本轮第 {{ st.round }}/{{ cfg.goal }} 个番茄</span>
        </div>
        <!-- 阶段互斥用 v-else-if 链保证任意时刻只有一个主按钮：
             NSpace 包多枚 v-if 在 running→break 切换时会残留旧按钮（实测复现） -->
        <div class="pm-actions">
          <n-button v-if="st.phase === 'idle' || st.phase === 'break'" type="primary" size="large" class="pm-start" @click="start">开始专注</n-button>
          <template v-else-if="st.phase === 'running'">
            <n-button @click="pause">暂停</n-button>
            <n-button @click="showAbandon = true">放弃</n-button>
          </template>
          <template v-else-if="st.phase === 'paused'">
            <n-button type="primary" @click="resume">继续</n-button>
            <n-button @click="showAbandon = true">放弃</n-button>
          </template>
        </div>
        <div class="pm-config-note muted-text">
          专注 {{ cfg.focusMin }} 分钟 · 短休 {{ cfg.shortMin }} 分钟 · 长休 {{ cfg.longMin }} 分钟 · 每 {{ cfg.longEvery }} 轮长休
        </div>
      </section>

      <aside class="pm-side">
        <div class="pm-card">
          <div class="card-title pm-card-title">今日统计</div>
          <div class="pm-stats">
            <div class="pm-stat"><strong>{{ stats.count }}</strong><span class="muted-text">番茄数</span></div>
            <div class="pm-stat"><strong>{{ stats.minutes }}m</strong><span class="muted-text">专注时长</span></div>
            <div class="pm-stat"><strong>{{ stats.interrupted }}</strong><span class="muted-text">中断次数</span></div>
            <div class="pm-stat"><strong>{{ stats.rate }}%</strong><span class="muted-text">完成率</span></div>
          </div>
        </div>

        <div class="pm-card">
          <div class="card-title pm-card-title">本周专注</div>
          <div class="pm-bars">
            <div v-for="(d, i) in week" :key="d.date" class="pm-bar">
              <i :style="{ height: Math.max(3, (d.minutes / weekMax) * 100) + '%' }"></i>
              <span>{{ ['一','二','三','四','五','六','日'][i] }}</span>
            </div>
          </div>
          <div class="pm-barnote muted-text">单位：分钟 · 数据保存在本机</div>
        </div>

        <div class="pm-card">
          <div class="card-title pm-card-title">最近会话</div>
          <div v-for="s in stats.sessions.slice(0, 5)" :key="s.id" class="pm-session">
            <span class="pm-session-name">{{ s.taskId ? (store.todos.find(t => t.id === s.taskId)?.title || '任务') : '未绑定' }}</span>
            <n-tag size="tiny" :type="s.status === '中断' ? 'warning' : 'success'">{{ s.status }}</n-tag>
            <span class="muted-text">{{ s.actualMin }} 分钟</span>
          </div>
          <n-empty v-if="!stats.sessions.length" description="还没有专注记录" size="small" />
        </div>
      </aside>
    </div>

    <!-- 切换任务 -->
    <n-modal v-model:show="showTaskPicker" preset="card" title="切换绑定任务" style="width:420px">
      <n-select
        v-model:value="taskPickerValue"
        :options="taskOptions"
        placeholder="选择一个待办任务"
        clearable
        filterable
      />
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button @click="showTaskPicker = false">取消</n-button>
          <n-button type="primary" @click="bindTask(taskPickerValue)">确定</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 中断原因 -->
    <n-modal v-model:show="showAbandon" preset="card" title="记录中断原因" style="width:400px">
      <n-radio-group v-model:value="abandonReason">
        <n-space vertical>
          <n-radio v-for="r in ['接电话', '被同事打断', '临时任务', '其他']" :key="r" :value="r">{{ r }}</n-radio>
        </n-space>
      </n-radio-group>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button @click="showAbandon = false">继续专注</n-button>
          <n-button type="primary" @click="abandon">确认中断</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 结束提示 -->
    <n-modal v-model:show="showFinish" preset="card" title="专注完成" style="width:380px">
      <div style="text-align:center">
        <div style="font-size:15px">专注完成！休息 {{ st.phase === 'break' ? cfg.shortMin : 5 }} 分钟吧</div>
        <div class="muted-text" style="margin-top:6px">已完成 {{ stats.count }} 个番茄</div>
      </div>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button @click="showFinish = false; skipBreak()">跳过休息</n-button>
          <n-button type="primary" @click="showFinish = false">开始休息</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 时长设置 -->
    <n-modal v-model:show="showSettings" preset="card" title="番茄钟设置" style="width:400px">
      <n-form label-placement="left" label-width="96" size="small">
        <n-form-item label="专注时长(分)"><n-input-number v-model:value="cfgDraft.focusMin" :min="1" :max="180" style="width:100%" /></n-form-item>
        <n-form-item label="短休(分)"><n-input-number v-model:value="cfgDraft.shortMin" :min="1" :max="60" style="width:100%" /></n-form-item>
        <n-form-item label="长休(分)"><n-input-number v-model:value="cfgDraft.longMin" :min="1" :max="120" style="width:100%" /></n-form-item>
        <n-form-item label="长休间隔"><n-input-number v-model:value="cfgDraft.longEvery" :min="2" :max="12" style="width:100%" /></n-form-item>
      </n-form>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button @click="showSettings = false">取消</n-button>
          <n-button type="primary" @click="saveCfg(cfgDraft)">保存</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 全屏专注 -->
    <div v-if="focusMode" class="pm-focus" style="background:var(--focus-bg);color:var(--on-primary)">
      <div class="pm-focus-time">{{ remainText }}</div>
      <div style="font-size:20px;color:var(--muted);max-width:70vw;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" :title="taskTitle">{{ taskTitle }}</div>
      <div class="pm-focus-hint" style="color:var(--muted)">保持专注，勿扰模式已开启</div>
      <div class="pm-focus-btns">
        <n-button @click="st.phase === 'running' ? pause() : resume()">{{ st.phase === 'running' ? '暂停' : '继续' }}</n-button>
        <n-button @click="exitFocus()">退出全屏</n-button>
      </div>
    </div>
  </PageHead>
    </div>
</template>



