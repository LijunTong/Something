<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import HomeCardTitle from '@/components/home/HomeCardTitle.vue'
import { NProgress, NButton, NModal, NForm, NFormItem, NInputNumber, useMessage } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { PomodoroConfig, PomodoroState, PomodoroStats, TodoRow } from '@/types/api'

const router = useRouter()
const message = useMessage()

const state = ref<PomodoroState | null>(null)
const stats = ref<PomodoroStats | null>(null)
const config = ref<PomodoroConfig | null>(null)
const todos = ref<TodoRow[]>([])
const remain = ref(0)
let timer: ReturnType<typeof setInterval> | null = null

function dayStart(): number {
  const d = new Date()
  d.setHours(0, 0, 0, 0)
  return d.getTime()
}
function mmss(sec: number): string {
  const s = Math.max(0, Math.round(sec))
  return String(Math.floor(s / 60)).padStart(2, '0') + ':' + String(s % 60).padStart(2, '0')
}

const boundTask = computed(() => {
  const id = state.value?.taskId
  if (!id) return null
  return todos.value.find((t) => t.id === id) || null
})
const plannedSec = computed(() => (state.value?.plannedSec || (config.value?.focusMin ?? 25) * 60))
const pct = computed(() => {
  // 圆环表达「已用时间」：待开始时 remain=planned → 0%，随时间推进到 100%，而不是一开始就满圈。
  const total = plannedSec.value || 1500
  const left = Math.max(0, Math.min(total, remain.value || total))
  return Math.max(0, Math.min(100, Math.round(((total - left) / total) * 100)))
})
const goal = computed(() => config.value?.goal ?? 4)
const doneCount = computed(() => stats.value?.count ?? 0)
const todayMinutes = computed(() => stats.value?.minutes ?? 0)
const interrupted = computed(() => stats.value?.interrupted ?? 0)
const recentSessions = computed(() => (stats.value?.sessions ?? []).slice(-3).reverse())
function hhmm(ts: number): string {
  const d = new Date(ts)
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
}

async function load() {
  if (!hasBridge()) return
  try {
    const [st, s, c, t] = await Promise.all([
      call(() => bridge().pomodoro.state(), null as unknown as PomodoroState),
      call(() => bridge().pomodoro.stats({ since: dayStart() }), null as unknown as PomodoroStats),
      call(() => bridge().pomodoro.config(), null as unknown as PomodoroConfig),
      call(() => bridge().todo.list({ onlyPending: true }), [] as TodoRow[])
    ])
    if (st) { state.value = st; remain.value = st.remainSec }
    stats.value = s
    config.value = c
    todos.value = t
  } catch (e) {
    log.exception('home.pomodoro', e)
  }
}

function primaryAction() {
  const phase = state.value?.phase
  if (!phase || phase === 'idle' || phase === 'break') void start()
  else if (phase === 'running') void pause()
  else void resume()
}

async function start() {
  try {
    const st = await call(() => bridge().pomodoro.start({ minutes: config.value?.focusMin ?? 25 }), null as unknown as PomodoroState)
    if (st) { state.value = st; remain.value = st.remainSec }
  } catch (e) {
    log.exception('home.pomodoro.start', e)
    message.error('开始专注失败：' + ((e as Error).message || '未知错误'))
  }
}

async function pause() {
  try {
    const st = await call(() => bridge().pomodoro.pause(), null as unknown as PomodoroState)
    if (st) { state.value = st; remain.value = st.remainSec }
  } catch (e) {
    log.exception('home.pomodoro.pause', e)
  }
}

async function resume() {
  try {
    const st = await call(() => bridge().pomodoro.resume(), null as unknown as PomodoroState)
    if (st) { state.value = st; remain.value = st.remainSec }
  } catch (e) {
    log.exception('home.pomodoro.resume', e)
  }
}

/** 每秒向主进程要一次状态（服务端 tick 按墙钟判定结束，幂等）：
 *  之前只在卡片里本地减秒，页面/主进程完成会话或改状态时卡片不跟随，
 *  按钮与剩余时间会一直停在旧阶段。 */
async function tick() {
  if (!hasBridge()) return
  try {
    const next = await call(() => bridge().pomodoro.tick(), null as unknown as PomodoroState)
    if (next) {
      const prevPhase = state.value?.phase
      if (next.phase !== prevPhase || next.remainSec !== remain.value) {
        state.value = next
        remain.value = next.remainSec
        // 阶段推进（专注结束/休息开始）伴随统计变化，顺带刷新一次
        if (next.phase !== prevPhase) void load()
      }
    }
  } catch (e) {
    log.exception('home.pomodoro.tick', e)
  }
}

/** 时长设置：入口在卡片菜单里，弹窗内改专注/休息分钟数与每日目标，保存即写配置 */
const showConfig = ref(false)
const saving = ref(false)
const cfg = ref({ focusMin: 25, shortMin: 5, longMin: 15, goal: 4 })

function onMenu(key: string) {
  if (key === 'config') openConfig()
  // 全屏专注：不弹窗，直接带着 ?immersive=1 进番茄钟页，Shell 会因此隐藏侧栏与顶栏
  else if (key === 'immersive') void router.push({ path: '/pomodoro', query: { immersive: '1' } })
}
function openConfig() {
  const c = config.value
  cfg.value = {
    focusMin: c?.focusMin ?? 25,
    shortMin: c?.shortMin ?? 5,
    longMin: c?.longMin ?? 15,
    goal: c?.goal ?? 4
  }
  showConfig.value = true
}
async function saveConfig() {
  saving.value = true
  try {
    const next = await call(() => bridge().pomodoro.saveConfig({
      focusMin: Math.max(1, Math.round(cfg.value.focusMin)),
      shortMin: Math.max(1, Math.round(cfg.value.shortMin)),
      longMin: Math.max(1, Math.round(cfg.value.longMin)),
      goal: Math.max(1, Math.round(cfg.value.goal))
    }), null as unknown as PomodoroConfig)
    if (next) config.value = next
    message.success('已保存时长设置')
    showConfig.value = false
    await load()
  } catch (e) {
    log.exception('home.pomodoro.config', e)
    message.error('保存失败：' + ((e as Error).message || '未知错误'))
  } finally {
    saving.value = false
  }
}

const refreshTick = useHomeCardRefresh('pomodoro')
watch(refreshTick, () => { void load() })

onMounted(async () => {
  await load()
  timer = setInterval(tick, 1000)
})
onBeforeUnmount(() => { if (timer) clearInterval(timer) })
</script>

<template>
  <section class="sec hc-card-pomodoro">
    <header class="sec-h">
      <HomeCardTitle icon="#i-pomodoro" label="番茄钟" route="/pomodoro" />
      <div class="sec-actions">
        <HomeCardMenu
          module="pomodoro"
          :actions="[{ label: '全屏专注', key: 'immersive' }, { label: '时长设置', key: 'config' }]"
          @action="onMenu"
        />
      </div>
    </header>

    <div class="b-pomo">
      <div class="b-ring">
        <n-progress
          type="circle"
          status="info"
          :percentage="pct"
          :stroke-width="5"
          :show-indicator="false"
          style="width: 80px; height: 80px"
        />
        <div class="txt">
          <b>{{ mmss(remain || plannedSec) }}</b>
          <span>剩余 {{ doneCount }}/{{ goal }}</span>
        </div>
      </div>
      <div class="b-seg" aria-hidden="true">
        <i v-for="i in goal" :key="i" :class="{ on: i <= doneCount }" />
      </div>
      <div class="task hc-row-link" role="button" tabindex="0" :title="'当前绑定任务：' + (boundTask?.title || '未绑定任务')" @click="router.push('/pomodoro')" @keydown.enter="router.push('/pomodoro')">
        <div class="task-line"><span class="lab">当前任务</span><b>{{ boundTask?.title || '未绑定任务' }}</b><button v-if="!boundTask" class="bind-tip" type="button" @click.stop="router.push('/pomodoro')">绑定</button></div>
      </div>
      <button class="act" type="button" @click="primaryAction">
        <svg class="i" viewBox="0 0 24 24"><use :href="state?.phase === 'running' ? '#i-pause' : '#i-play'" /></svg>
        {{ state?.phase === 'running' ? '暂停' : state?.phase === 'paused' ? '继续' : '开始专注' }}
      </button>
      <div class="b-stats">
        <div><b>{{ doneCount }}</b><span>番茄</span></div>
        <div><b>{{ todayMinutes }}</b><span>分钟</span></div>
        <div><b>{{ interrupted }}</b><span>中断</span></div>
        <div><b>{{ goal }}</b><span>目标</span></div>
      </div>
      <div v-if="recentSessions.length" class="b-log">
        <div v-for="s in recentSessions" :key="s.id">
          <span>{{ hhmm(s.startedAt) }}</span>
          <b>{{ boundTask && s.taskId === boundTask.id ? boundTask.title : (s.tag || '未绑定任务') }}</b>
        </div>
      </div>
    </div>

    <div class="b-foot">
      <span>第 {{ state?.round ?? 1 }} 轮</span>
      <span>今日 {{ doneCount }} 个番茄</span>
    </div>

    <n-modal v-model:show="showConfig" to="body" preset="card" style="width:420px" title="时长设置">
      <n-form label-placement="left" :label-width="92">
        <n-form-item label="专注时长">
          <n-input-number v-model:value="cfg.focusMin" :min="1" :max="180" style="width:100%">
            <template #suffix>分钟</template>
          </n-input-number>
        </n-form-item>
        <n-form-item label="短休息">
          <n-input-number v-model:value="cfg.shortMin" :min="1" :max="60" style="width:100%">
            <template #suffix>分钟</template>
          </n-input-number>
        </n-form-item>
        <n-form-item label="长休息">
          <n-input-number v-model:value="cfg.longMin" :min="1" :max="120" style="width:100%">
            <template #suffix>分钟</template>
          </n-input-number>
        </n-form-item>
        <n-form-item label="每日目标">
          <n-input-number v-model:value="cfg.goal" :min="1" :max="30" style="width:100%">
            <template #suffix>个</template>
          </n-input-number>
        </n-form-item>
      </n-form>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button size="small" @click="showConfig = false">取消</n-button>
          <n-button size="small" type="primary" :loading="saving" @click="saveConfig">保存</n-button>
        </div>
      </template>
    </n-modal>
  </section>
</template>
