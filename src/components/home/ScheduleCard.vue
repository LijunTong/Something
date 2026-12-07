<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import HomeCardTitle from '@/components/home/HomeCardTitle.vue'
import { NEmpty, NSpin, NButton, NModal, NForm, NFormItem, NInput, NSelect, NDatePicker, useMessage } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { triggerHomeRefresh } from '@/composables/useHomeRefresh'
import { useAutoRows } from '@/composables/useAutoRows'
import type { ScheduleRow } from '@/types/api'

const router = useRouter()
const message = useMessage()
const root = ref<HTMLElement | null>(null)
const rows = ref<ScheduleRow[]>([])
const loading = ref(false)

function dayStart(d = new Date()): number {
  const x = new Date(d)
  x.setHours(0, 0, 0, 0)
  return x.getTime()
}
function hhmm(ts: number): string {
  const d = new Date(ts)
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
}
function minutes(row: ScheduleRow): number {
  return Math.max(0, Math.round((row.endAt - row.startAt) / 60000))
}
const visibleRows = useAutoRows(root, { rowPx: 46, chromePx: 54, fallback: 4 })
const list = computed(() => rows.value.slice(0, visibleRows.value))
const nextRow = computed(() => rows.value.filter((r) => r.startAt > Date.now()).sort((a, b) => a.startAt - b.startAt)[0] || null)
const totalHours = computed(() => {
  const mins = rows.value.reduce((sum, r) => sum + minutes(r), 0)
  return Math.round((mins / 60) * 10) / 10
})
function statusOf(row: ScheduleRow): string {
  const t = Date.now()
  if (row.startAt <= t && row.endAt >= t) return '进行中'
  if (row.startAt > t) return '待开始'
  return '已结束'
}

async function load() {
  if (!hasBridge()) return
  loading.value = true
  try {
    const from = dayStart()
    rows.value = await call(() => bridge().schedule.range({ from, to: from + 86400000 }), [] as ScheduleRow[])
  } catch (e) {
    log.exception('home.schedule', e)
  } finally {
    loading.value = false
  }
}
/** 新增日程：入口在卡片菜单里，弹窗内填写后直接创建，不跳日程页 */
const showCreate = ref(false)
const saving = ref(false)
const form = ref({ title: '', range: null as [number, number] | null, place: '', remindMin: 0, note: '' })

function openCreate() {
  const now = Date.now()
  form.value = { title: '', range: [now, now + 3600000], place: '', remindMin: 0, note: '' }
  showCreate.value = true
}
function onMenu(key: string) {
  if (key === 'create') openCreate()
}
async function submitCreate() {
  const title = form.value.title.trim()
  const r = form.value.range
  if (!title) { message.warning('先写个日程标题'); return }
  if (!r || !r[0] || !r[1]) { message.warning('选一下开始和结束时间'); return }
  saving.value = true
  try {
    await call(() => bridge().schedule.create({
      title,
      startAt: r[0],
      endAt: r[1],
      place: form.value.place || null,
      remindMin: form.value.remindMin,
      note: form.value.note || null
    }))
    message.success('已添加日程')
    showCreate.value = false
    await load()
    triggerHomeRefresh('schedule')
  } catch (e) {
    message.error('添加失败：' + ((e as Error).message || '未知错误'))
  } finally {
    saving.value = false
  }
}

onMounted(load)
const refreshTick = useHomeCardRefresh('schedule')
watch(refreshTick, () => { void load() })
</script>

<template>
  <section ref="root" class="sec hc-card-schedule">
    <header class="sec-h">
      <HomeCardTitle icon="#i-calendar" label="今日日程" :count="rows.length" route="/schedule" />
      <div class="sec-actions">
        <HomeCardMenu module="schedule" :actions="[{ label: '新增日程', key: 'create' }]" @action="onMenu" />
      </div>
    </header>

    <n-spin :show="loading">
      <n-empty :show-icon="false" v-if="!list.length" size="small" description="今天没有安排" />
      <ul v-else class="b-tl">
        <li
          v-for="(row, i) in list"
          :key="row.id + '-' + i"
          class="hc-row-link"
          role="button"
          tabindex="0"
          @click="router.push({ path: '/schedule', query: { focus: row.id, at: String(row.startAt) } })"
          @keydown.enter="router.push({ path: '/schedule', query: { focus: row.id, at: String(row.startAt) } })"
        >
          <time>{{ row.allDay ? '全天' : hhmm(row.startAt) }}</time>
          <div>
            <h3>{{ row.title }}</h3>
            <p>{{ row.place || row.note || '未填写地点' }}<template v-if="!row.allDay"> · {{ minutes(row) }} 分钟</template></p>
          </div>
          <span class="st" :class="{ live: statusOf(row) === '进行中', next: statusOf(row) === '待开始' }"><i />{{ statusOf(row) }}</span>
        </li>
      </ul>
    </n-spin>

    <div class="b-foot">
      <span>下一个 <b>{{ nextRow ? hhmm(nextRow.startAt) + ' ' + nextRow.title : '—' }}</b></span>
      <span>今日 {{ totalHours }} 小时</span>
    </div>
  </section>

  <n-modal v-model:show="showCreate" to="body" preset="card" style="width:500px" title="新增日程">
    <n-form label-placement="left" :label-width="60">
      <n-form-item label="标题">
        <n-input v-model:value="form.title" placeholder="做什么？" @keydown.enter="submitCreate" />
      </n-form-item>
      <n-form-item label="时间">
        <n-date-picker v-model:value="form.range" type="datetimerange" clearable style="width:100%" />
      </n-form-item>
      <n-form-item label="地点">
        <n-input v-model:value="form.place" placeholder="可选" />
      </n-form-item>
      <n-form-item label="提醒">
        <n-select
          v-model:value="form.remindMin"
          :options="[{ label: '不提醒', value: 0 }, { label: '提前 5 分钟', value: 5 }, { label: '提前 15 分钟', value: 15 }, { label: '提前 30 分钟', value: 30 }, { label: '提前 1 小时', value: 60 }]"
        />
      </n-form-item>
      <n-form-item label="备注">
        <n-input v-model:value="form.note" type="textarea" :rows="2" placeholder="可选" />
      </n-form-item>
    </n-form>
    <template #footer>
      <div style="display:flex;justify-content:flex-end;gap:8px">
        <n-button size="small" @click="showCreate = false">取消</n-button>
        <n-button size="small" type="primary" :loading="saving" @click="submitCreate">保存</n-button>
      </div>
    </template>
  </n-modal>
</template>

