<script setup lang="ts">
import { ref, computed, nextTick, onMounted, watch } from 'vue'
import { useMessage, useDialog, NButton, NInput, NSelect, NModal, NForm, NFormItem, NDrawer, NDrawerContent, NSpace, NTag, NCheckbox, NEmpty, NDatePicker, NAlert, NDropdown } from 'naive-ui'
import { useAppStore } from '@/stores/app'
import PageHead from '@/components/PageHead.vue'
import AppTabs from '@/components/ui/AppTabs.vue'
import type { TabItem } from '@/components/ui/types'
import { call, bridge, plain } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useFocusQuery } from '@/composables/useFocusQuery'
import { useRefreshOnActivate } from '@/composables/usePageCache'
import type { ScheduleRow, CalendarRow } from '@/types/api'
import '@/styles/schedule.css'

const store = useAppStore()
const message = useMessage()
const dialog = useDialog()

// 日程页采用「石墨控制台」深色皮肤：只改外观，不动任何数据与交互逻辑。
// 深浅色由根级 NConfigProvider 统一提供，页面自身的发丝线/卡片用 .sc-graphite 作用域样式。

// 深链定位：仪表盘点某条日程 → /schedule?focus=<id>&at=<startAt>，落地后切到那天、打开抽屉并高亮
const {
  focusId: focusKey,
  focusAt: focusAtQuery,
  hint: hint,
  highlight: highlightId,
  locate: locateFocus,
  miss: missFocus,
  dismiss: dismissHint
} = useFocusQuery()
/** 实际命中的那一次实例时间（重复日程同一个 id 有多条），优先于 query 里的 at */
const focusedAt = ref('')
function isFocused(e: ScheduleRow): boolean {
  if (highlightId.value !== e.id) return false
  const key = String(e.instanceAt ?? e.startAt)
  if (focusedAt.value) return key === focusedAt.value
  if (focusAtQuery.value) return key === focusAtQuery.value
  return true
}

const events = ref<ScheduleRow[]>([])
const mixCalendars = ref<CalendarRow[]>([])
const calValue = ref<number>(Date.now())
const panelYear = ref(new Date().getFullYear())
const panelMonth = ref(new Date().getMonth() + 1)
const selected = ref<ScheduleRow | null>(null)
const showDrawer = ref(false)
const showModal = ref(false)
/** 有值表示正在编辑这条日程，为空表示新建 */
const editingId = ref<string | null>(null)
const showList = ref(false)
const conflicts = ref<string[]>([])
const form = ref({
  title: '',
  startAt: null as number | null,
  endAt: null as number | null,
  place: '',
  calendarId: null as string | null,
  remindMin: 10,
  recurRule: 'none',
  note: ''
})

// 日历分类只来自本机数据库，页面不再内置示例分类
const calendars = computed(() => mixCalendars.value)

const monthLabel = computed(() => panelYear.value + ' 年 ' + panelMonth.value + ' 月')
const monthEvents = computed(() => events.value)

function monthRange(year: number, month: number) {
  const from = new Date(year, month - 1, 1).getTime()
  const to = new Date(year, month, 0, 23, 59, 59).getTime()
  return { from, to }
}

function keyOf(ts: number) {
  const d = new Date(ts)
  return d.getFullYear() + '-' + (d.getMonth() + 1) + '-' + d.getDate()
}
// 分组筛选：默认 null = 显示全部；点击筛选栏单选一个分组，再点一次回到全部。
const activeCalId = ref<string | null>(null)
function byActive(list: ScheduleRow[]): ScheduleRow[] {
  return activeCalId.value ? list.filter((e) => e.calendarId === activeCalId.value) : list
}
const eventsByDay = computed(() => {
  const map: Record<string, ScheduleRow[]> = {}
  for (const e of byActive(events.value)) {
    const k = keyOf(e.instanceAt ?? e.startAt)
    if (!map[k]) map[k] = []
    map[k].push(e)
  }
  for (const k in map) map[k].sort((a, b) => (a.instanceAt ?? a.startAt) - (b.instanceAt ?? b.startAt))
  return map
})

function eventsOfDay(year: number, month: number, date: number) {
  return eventsByDay.value[year + '-' + month + '-' + date] || []
}

const WEEK_LABELS = ['周一', '周二', '周三', '周四', '周五', '周六', '周日']

/** 月网格：周一为首列，向前补到整周，末尾整行全是下月日期时裁掉 */
const monthCells = computed(() => {
  const y = panelYear.value
  const m = panelMonth.value
  const offset = (new Date(y, m - 1, 1).getDay() + 6) % 7
  const todayKey = keyOf(Date.now())
  const selKey = keyOf(calValue.value)
  const cells: Array<{ ts: number; day: number; inMonth: boolean; isToday: boolean; isSelected: boolean; events: ScheduleRow[] }> = []
  for (let i = 0; i < 42; i++) {
    const d = new Date(y, m - 1, 1 - offset + i)
    const ts = d.getTime()
    const k = keyOf(ts)
    cells.push({
      ts,
      day: d.getDate(),
      inMonth: d.getFullYear() === y && d.getMonth() + 1 === m,
      isToday: k === todayKey,
      isSelected: k === selKey,
      events: eventsByDay.value[k] ?? []
    })
  }
  while (cells.length > 35 && !cells.slice(-7).some((c) => c.inMonth)) cells.length -= 7
  return cells
})

function shiftMonth(delta: number) {
  const d = new Date(panelYear.value, panelMonth.value - 1 + delta, 1)
  onPanelChange({ year: d.getFullYear(), month: d.getMonth() + 1 })
}

/** 点某天只切当日侧栏；点到上/下月的日期时顺带把面板切过去 */
function pickDay(c: { ts: number; inMonth: boolean }) {
  calValue.value = c.ts
  if (!c.inMonth) {
    const d = new Date(c.ts)
    onPanelChange({ year: d.getFullYear(), month: d.getMonth() + 1 })
  }
}

function fmtTime(ts: number) {
  const d = new Date(ts)
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
}
/** 把时间戳格式化成 YYYY年M月D日。数值参数，避免把响应式对象直接交给 Date。 */
function fmtDateFull(e: ScheduleRow) {
  const ts = Number(e.instanceAt ?? e.startAt)
  const d = new Date(ts)
  return d.getFullYear() + '年' + (d.getMonth() + 1) + '月' + d.getDate() + '日'
}

function fmtRange(e: ScheduleRow) {
  const st = e.instanceAt ?? e.startAt
  const en = e.instanceAt ? e.instanceAt + (e.endAt - e.startAt) : e.endAt
  return fmtTime(st) + ' - ' + fmtTime(en)
}
function colorOf(e: ScheduleRow) {
  const n = e.calendarName || ''
  if (n === '个人') return 'orange'
  if (n === '学习') return 'green'
  return 'blue'
}

async function load() {
  const r = monthRange(panelYear.value, panelMonth.value)
  events.value = await call(() => bridge().schedule.range({ from: r.from, to: r.to }), [] as ScheduleRow[])
  let cals = await call(() => bridge().schedule.calendars(), [] as CalendarRow[])
  // 筛选已改为前端单选（activeCalId），分组不再持久化显隐：
  // 历史数据里 visible=0 的分组在这里一次性归一化回显示，服务端查询不过滤。
  if (cals.some((c) => !c.visible || (c.visible as unknown) === 0)) {
    for (const c of cals) {
      if (!c.visible || (c.visible as unknown) === 0) await call(() => bridge().schedule.toggleCalendar({ id: c.id, visible: true }))
    }
    cals = await call(() => bridge().schedule.calendars(), [] as CalendarRow[])
  }
  mixCalendars.value = cals.map((c) => ({ ...c, visible: true }))
  detectConflicts()
}

function detectConflicts() {
  const list: string[] = []
  for (const k in eventsByDay.value) {
    const evs = eventsByDay.value[k]
    for (let i = 0; i < evs.length - 1; i++) {
      const a = evs[i]
      const b = evs[i + 1]
      if ((a.instanceAt ?? a.startAt) + (a.endAt - a.startAt) > (b.instanceAt ?? b.startAt)) {
        list.push(a.title + ' 与「' + b.title + '」时间冲突')
      }
    }
  }
  conflicts.value = Array.from(new Set(list))
}

function onPanelChange(info: { year: number; month: number }) {
  if (info.year === panelYear.value && info.month === panelMonth.value) return
  panelYear.value = info.year
  panelMonth.value = info.month
  void load()
}

function goToday() {
  const now = new Date()
  calValue.value = now.getTime()
  panelYear.value = now.getFullYear()
  panelMonth.value = now.getMonth() + 1
  void load()
}

/** 分组显隐的唯一入口：侧栏勾选框与「分组管理」里的开关都走这里，避免两处状态不同步 */
async function setCalVisible(c: CalendarRow, visible: boolean) {
  try {
    const rows = await call(() => bridge().schedule.toggleCalendar({ id: c.id, visible }))
    // 服务端 visible 可能是 0/1，统一转布尔（与 load() 里的归一化保持一致）
    mixCalendars.value = rows.map((x) => ({ ...x, visible: x.visible !== false && (x.visible as unknown) !== 0 }))
    await load()
  } catch (e) {
    message.error((e as Error).message)
    await load()
  }
}

/** 分组管理：改名 / 新增 / 删除；默认分组只能改名，删除时日程迁移到它 */
const showCalManage = ref(false)
const newCalName = ref('')
const editingCalId = ref<string | null>(null)
const calDraftName = ref('')
const defaultCalendar = computed(() => calendars.value.find((c) => c.isDefault) || null)

function startEditCal(c: CalendarRow) {
  editingCalId.value = c.id
  calDraftName.value = c.name
}

function cancelEditCal() {
  editingCalId.value = null
  calDraftName.value = ''
}

async function saveCalName(c: CalendarRow) {
  const name = calDraftName.value.trim()
  if (!name) { message.warning('请填写分组名称'); return }
  if (name === c.name) { cancelEditCal(); return }
  try {
    await call(() => bridge().schedule.updateCalendar({ id: c.id, name }))
    message.success('已把分组改名为「' + name + '」')
    cancelEditCal()
    await load()
  } catch (e) {
    message.error((e as Error).message)
  }
}

async function addCal() {
  const name = newCalName.value.trim()
  if (!name) { message.warning('请填写分组名称'); return }
  if (calendars.value.some((c) => c.name === name)) { message.warning('已存在同名分组'); return }
  try {
    await call(() => bridge().schedule.createCalendar({ name }))
    message.success('已新增分组「' + name + '」')
    newCalName.value = ''
    await load()
  } catch (e) {
    message.error((e as Error).message)
  }
}

/** 删除分组：日程不删，整体移到默认分组；有存量时先提示条数与去向 */
async function confirmRemoveCal(c: CalendarRow) {
  // 月视图只持有当月事件，跨月分组的条数由主进程统计，避免提示漏算
  const local = events.value.filter((e) => e.calendarId === c.id).length
  const affected = await call(() => bridge().schedule.calendarUsage(c.id), local)
  const fallback = defaultCalendar.value
  const fallbackName = fallback && fallback.id !== c.id ? fallback.name : '默认分组'
  dialog.warning({
    title: '删除分组',
    content: affected
      ? '「' + c.name + '」下还有 ' + affected + ' 条日程，删除分组后这些日程会移到「' + fallbackName + '」，不会被删除。确定删除？'
      : '确定删除分组「' + c.name + '」？',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        await call(() => bridge().schedule.removeCalendar(c.id))
        if (form.value.calendarId === c.id) form.value.calendarId = fallback ? fallback.id : null
        message.success(affected ? '已删除分组，' + affected + ' 条日程已移到「' + fallbackName + '」' : '已删除分组')
        await load()
      } catch (e) {
        message.error((e as Error).message)
      }
    }
  })
}

function openEvent(e: ScheduleRow) { selected.value = e; showDrawer.value = true }

/** 深链定位：目标可能在别的月份，先按 id 取真实开始时间，切月重载后再打开抽屉。 */
async function applyFocus(id: string, at?: string): Promise<void> {
  const key = String(id || '')
  if (!key) return
  const listed = events.value.find((e) => e.id === key)
  const one = listed || (await call(() => bridge().schedule.get(key), null as ScheduleRow | null))
  if (!one) { missFocus(); return }
  const start = Number(at || 0) || Number(one.instanceAt ?? one.startAt) || Date.now()
  const d = new Date(start)
  calValue.value = start
  focusedAt.value = ''
  if (d.getFullYear() !== panelYear.value || d.getMonth() + 1 !== panelMonth.value) {
    panelYear.value = d.getFullYear()
    panelMonth.value = d.getMonth() + 1
  }
  await load()
  let target = events.value.find((e) => e.id === key && String(e.instanceAt ?? e.startAt) === String(start))
  if (!target) target = events.value.find((e) => e.id === key)
  if (!target) { missFocus(); return }
  focusedAt.value = String(target.instanceAt ?? target.startAt)
  openEvent(target)
  await locateFocus(key, '来自仪表盘：' + target.title + ' · ' + fmtDateFull(target), focusedAt.value)
}

/** 新建一律默认今天：开始取此刻，结束取今天 23:59。
    之前是「按月视图里选中的那天预填」，只要先在日历里点过某天（或深链定位切过日期），
    再点新建就落到那天去，看起来像是新建到了昨天。默认值不该受历史选择影响。 */
function openCreate() {
  editingId.value = null
  const now = new Date()
  const startAt = now.getTime()
  const dayEnd = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 0, 0).getTime()
  const endAt = dayEnd > startAt ? dayEnd : startAt + 3600000
  form.value = {
    title: '',
    startAt,
    endAt,
    place: '',
    calendarId: defaultCalendar.value?.id ?? calendars.value[0]?.id ?? null,
    remindMin: 10,
    recurRule: 'none',
    note: ''
  }
  conflicts.value = []
  showModal.value = true
}

/** 详情抽屉里的「编辑」：把当前值填进同一个弹窗，保存时走 update。 */
function openEdit(e: ScheduleRow) {
  editingId.value = e.id
  const start = e.instanceAt ?? e.startAt
  form.value = {
    title: e.title,
    startAt: start,
    endAt: start + (e.endAt - e.startAt),
    place: e.place || '',
    calendarId: e.calendarId,
    remindMin: e.remindMin,
    recurRule: e.recurRule || 'none',
    note: e.note || ''
  }
  conflicts.value = []
  showDrawer.value = false
  showModal.value = true
}

async function recheck() {
  const s = form.value.startAt
  const e = form.value.endAt
  if (!s || !e || e <= s) { conflicts.value = []; return }
  const rows = await call(() => bridge().schedule.checkConflict({ startAt: s, endAt: e }), [] as Array<{ id: string; title: string }>)
  conflicts.value = rows.map((r) => '与「' + r.title + '」时间冲突')
}

async function save() {
  if (!form.value.title.trim()) { message.warning('请填写标题'); return }
  const s = form.value.startAt
  const e = form.value.endAt
  if (!s || !e || e <= s) { message.warning('请选择正确的开始与结束时间'); return }
  try {
    const payload = {
      title: form.value.title.trim(),
      startAt: s,
      endAt: e,
      calendarId: form.value.calendarId,
      place: form.value.place || null,
      remindMin: form.value.remindMin,
      recurRule: form.value.recurRule === 'none' ? null : form.value.recurRule,
      note: form.value.note || null
    }
    if (editingId.value) {
      await call(() => bridge().schedule.update(plain({ id: editingId.value as string, ...payload })))
      message.success('日程已更新')
    } else {
      await call(() => bridge().schedule.create(plain(payload)))
      message.success('日程已创建')
    }
    showModal.value = false
    editingId.value = null
    // 新建/编辑到「当前隐藏的分组」时，自动把该分组恢复显示：
    // 否则刚写完的日程会被显隐筛选挡住，看起来像「新增完不显示」。
    const target = calendars.value.find((c) => c.id === payload.calendarId)
    if (target && !target.visible) await setCalVisible(target, true)
    await load()
  } catch (err) { message.error((err as Error).message) }
}

function removeEvent(e: ScheduleRow) {
  dialog.warning({
    title: '删除日程',
    content: '确定删除「' + e.title + '」？',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      await call(() => bridge().schedule.remove(e.id))
      showDrawer.value = false
      await load()
      message.success('已删除')
    }
  })
}

async function saveNote(v: string) {
  const cur = selected.value
  if (!cur) return
  await call(() => bridge().schedule.update({ id: cur.id, note: v }))
  message.success('备注已保存')
}

async function exportICS() {
  const r = monthRange(panelYear.value, panelMonth.value)
  const text = await call(() => bridge().schedule.exportICS({ from: r.from, to: r.to }), '')
  if (!text) { message.warning('无数据可导出'); return }
  const blob = new Blob([text], { type: 'text/calendar;charset=utf-8' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = 'schedule-' + panelYear.value + '-' + panelMonth.value + '.ics'
  a.click()
  URL.revokeObjectURL(a.href)
  message.success('已导出 ICS')
}

/** 页头只留高频操作，日历分组与导出收进「更多」 */
const moreOptions = [
  { label: '日历分组', key: 'calendars' },
  { label: '导出 ICS', key: 'ics' }
]

function onMore(key: string) {
  if (key === 'calendars') showCalManage.value = true
  else if (key === 'ics') void exportICS()
}

/**
 * 日程 → 待办：同步标题、截止时间、清单、备注、关联日程 ID。
 * 截止时间取日程开始时间，这样待办列表里能按「今天/本周」正确归类。
 */
async function toTodo() {
  const cur = selected.value
  if (!cur) return

  const startAt = cur.instanceAt ?? cur.startAt
  // 日程分类映射到同名待办清单；没有同名清单就落到默认清单
  const matchedList = store.todoLists.find((l) => l.name === cur.calendarName)

  try {
    await store.addTodo(cur.title, {
      listId: matchedList ? matchedList.id : null,
      priority: '重要不紧急',
      dueAt: startAt,
      remindAt: cur.remindMin > 0 ? startAt - cur.remindMin * 60000 : null,
      note: cur.note || null,
      scheduleId: cur.id,
      sourceType: 'schedule',
      sourceRef: cur.id
    })
    message.success('已转为待办，截止时间同步为 ' + fmtTime(startAt))
    showDrawer.value = false
  } catch (e) {
    log.exception('schedule.toTodo', e)
    message.error('转换失败：' + (e as Error).message)
  }
}

const calOptions = computed(() => calendars.value.map((c) => ({ label: c.name, value: c.id })))
const remindOptions = [5, 10, 30].map((m) => ({ label: '提前 ' + m + ' 分钟', value: m }))
const recurOptions = [
  { label: '不重复', value: 'none' },
  { label: '每天', value: 'daily' },
  { label: '每周', value: 'weekly' },
  { label: '每月', value: 'monthly' }
]
function recurText(r: string | null) {
  if (r === 'daily') return '每天'
  if (r === 'weekly') return '每周'
  if (r === 'monthly') return '每月'
  return '不重复'
}

const dayList = computed(() => eventsOfDay(new Date(calValue.value).getFullYear(), new Date(calValue.value).getMonth() + 1, new Date(calValue.value).getDate()))

/* —— 周视图：设计稿 page-schedule 的「周条 + 当日时间轴」—— */
const viewMode = ref<'week' | 'month'>('week')
const VIEW_MODE_TABS: TabItem[] = [
  { key: 'week', label: '周' },
  { key: 'month', label: '月' }
]
const viewModeTab = computed({
  get: () => viewMode.value,
  set: (v: string) => { viewMode.value = v === 'month' ? 'month' : 'week' }
})
// 切到月视图时收起详情抽屉：月网格需要整宽，否则列被 424px 抽屉压窄、事件条截断
watch(viewMode, () => { showDrawer.value = false })
const ROW_H = 46
const WEEKDAY_FULL = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六']

const weekDays = computed(() => {
  const d = new Date(calValue.value)
  const offset = (d.getDay() + 6) % 7
  const monday = new Date(d.getFullYear(), d.getMonth(), d.getDate() - offset)
  const todayKey = keyOf(Date.now())
  const selKey = keyOf(calValue.value)
  return Array.from({ length: 7 }, (_, i) => {
    const x = new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + i)
    const k = keyOf(x.getTime())
    return {
      ts: x.getTime(),
      label: WEEK_LABELS[i],
      day: x.getDate(),
      inMonth: x.getMonth() === panelMonth.value - 1 && x.getFullYear() === panelYear.value,
      isToday: k === todayKey,
      isSelected: k === selKey,
      count: (eventsByDay.value[k] || []).length
    }
  })
})

function pickWeekDay(d: { ts: number; inMonth: boolean }) {
  calValue.value = d.ts
  if (!d.inMonth) {
    const x = new Date(d.ts)
    panelYear.value = x.getFullYear()
    panelMonth.value = x.getMonth() + 1
    void load()
  }
}

const dayTitle = computed(() => {
  const d = new Date(calValue.value)
  return (d.getMonth() + 1) + ' 月 ' + d.getDate() + ' 日，' + WEEKDAY_FULL[d.getDay()]
})

const dayMinutes = computed(() => dayList.value.reduce((sum, e) => sum + Math.max(0, (e.endAt - e.startAt) / 60000), 0))
const dayDurationText = computed(() => {
  const mins = Math.round(dayMinutes.value)
  if (!mins) return '没有安排'
  const h = Math.floor(mins / 60)
  const m = mins % 60
  return h ? h + ' 小时' + (m ? ' ' + m + ' 分' : '') : m + ' 分'
})
const nextEvent = computed(() => dayList.value.find((e) => (e.instanceAt ?? e.startAt) > Date.now()))
const nextEventText = computed(() => nextEvent.value ? '下一个 ' + fmtTime(nextEvent.value.instanceAt ?? nextEvent.value.startAt) + ' ' + nextEvent.value.title : '今天已无安排')

const timelineStartHour = computed(() => {
  if (!dayList.value.length) return 8
  const earliest = Math.min(...dayList.value.map((e) => {
    const d = new Date(e.instanceAt ?? e.startAt)
    return d.getHours() + (d.getMinutes() > 0 ? 1 : 0)
  }))
  return Math.max(0, Math.min(8, earliest))
})
const timelineEndHour = computed(() => {
  if (!dayList.value.length) return 20
  const latest = Math.max(...dayList.value.map((e) => {
    const d = new Date(e.instanceAt ?? e.startAt)
    return d.getHours() + Math.ceil((e.endAt - e.startAt) / 3600000)
  }))
  return Math.min(24, Math.max(20, latest + 1))
})
const timelineHours = computed(() => {
  const out: number[] = []
  for (let h = timelineStartHour.value; h < timelineEndHour.value; h++) out.push(h)
  return out
})
const timelineTotalHeight = computed(() => timelineHours.value.length * ROW_H)

function eventTop(e: ScheduleRow) {
  const d = new Date(e.instanceAt ?? e.startAt)
  const mins = (d.getHours() - timelineStartHour.value) * 60 + d.getMinutes()
  return Math.max(0, (mins / 60) * ROW_H)
}
function eventHeight(e: ScheduleRow) {
  return Math.max(52, ((e.endAt - e.startAt) / 60000 / 60) * ROW_H)
}
function eventStatus(e: ScheduleRow) {
  const s = e.instanceAt ?? e.startAt
  const end = s + (e.endAt - e.startAt)
  const now = Date.now()
  if (now >= s && now < end) return { text: '进行中', cls: 'live' }
  if (now < s) return { text: '待开始', cls: nextEvent.value && nextEvent.value.id === e.id ? 'next' : '' }
  return { text: '已结束', cls: 'done' }
}
const nowTop = computed(() => {
  if (keyOf(calValue.value) !== keyOf(Date.now())) return null
  const now = new Date()
  const mins = (now.getHours() - timelineStartHour.value) * 60 + now.getMinutes()
  if (mins < 0 || mins > (timelineEndHour.value - timelineStartHour.value) * 60) return null
  return (mins / 60) * ROW_H
})

/** 时间轴默认滚动到「现在」附近：空的早晚时段不再占满首屏 */
const tlScrolled = ref(false)
watch(nowTop, (v) => {
  if (tlScrolled.value || v === null) return
  tlScrolled.value = true
  // 布局可能晚于首次触发（视口/卡片挂载时序）：短轮询几帧直到时间轴有高度
  const t0 = Date.now()
  const iv = setInterval(() => {
    const el = document.querySelector('.sc-timeline')
    if (el && el.clientHeight > 120) {
      clearInterval(iv)
      el.scrollTop = Math.max(0, v - el.clientHeight / 2)
    } else if (Date.now() - t0 > 6000) clearInterval(iv)
  }, 120)
}, { immediate: true })

const nowLabel = computed(() => fmtTime(Date.now()))

function pad2(n: number) { return String(n).padStart(2, '0') }

function openCreateAt(startAt: number) {
  openCreate()
  form.value.startAt = startAt
  form.value.endAt = startAt + 3600000
}

function onTrackDblclick(ev: MouseEvent) {
  const el = ev.currentTarget as HTMLElement
  const y = ev.clientY - el.getBoundingClientRect().top
  const raw = timelineStartHour.value * 60 + (y / ROW_H) * 60
  const mins = Math.max(0, Math.min(23 * 60 + 45, Math.round(raw / 15) * 15))
  const d = new Date(calValue.value)
  d.setHours(Math.floor(mins / 60), mins % 60, 0, 0)
  openCreateAt(d.getTime())
}


onMounted(async () => {
  await load()
  await applyFocus(focusKey.value, focusAtQuery.value)
})
// 同一页面里再从仪表盘点另一条日程时重新定位
watch([focusKey, focusAtQuery], () => { void applyFocus(focusKey.value, focusAtQuery.value) })
// 日程页没有订阅 data-changed，缓存回来时自己补一次，避免看到别处刚改过的旧数据
useRefreshOnActivate(() => load())
</script>

<template>
  <div class="sc-wrap sc-graphite" :class="{ 'drawer-open': showDrawer }">
  <PageHead back large title="日程">
    <template #crumb><RouterLink to="/">首页</RouterLink><span class="sl">/</span><span>{{ $route.meta.title }}</span></template>
    <template #subtitle>
      <template v-if="viewMode === 'week'">{{ dayTitle }} · {{ dayList.length }} 个日程 · {{ nextEventText }}</template>
      <template v-else>{{ dayTitle }} · 本月 {{ monthEvents.length }} 个日程 · 点日期看当日安排</template>
    </template>
    <template #actions>
      <n-button size="medium" @click="goToday">今天</n-button>
      <AppTabs v-model="viewModeTab" variant="line" :items="VIEW_MODE_TABS" aria-label="日程视图" />
      <n-dropdown trigger="click" :options="moreOptions" placement="bottom-end" @select="onMore">
        <n-button size="medium">更多</n-button>
      </n-dropdown>
      <n-button size="medium" type="primary" @click="openCreate">新建日程</n-button>
    </template>

    <n-alert v-if="hint" :type="hint.type" closable :bordered="false" class="focus-hint" @close="dismissHint">
      <div class="focus-hint-row">
        <span>{{ hint.text }}</span>
        <n-button text size="tiny" @click="dismissHint">清除定位</n-button>
      </div>
    </n-alert>

    <!-- 左栏（周/月共用）：日历分组筛选 + 当日日程，宽度与信息流/邮件/待办一致 -->
    <div class="sc-view-layout">
      <aside class="sc-month-side">
        <div class="card" style="padding:12px">
          <div class="side-nav-group sc-rail-head">
            <span>我的日历</span>
            <n-button text size="tiny" @click="showCalManage = true">分组管理</n-button>
          </div>
          <!-- 与待办「我的清单」同构：side-nav 行，选中(=勾选显示)态主色反白，点行切换显隐 -->
          <!-- 单选筛选：默认全部；点分组只看该组，再点一次回到全部 -->
          <a class="side-nav" :class="{ on: activeCalId === null }" href="#" @click.prevent="activeCalId = null">
            <span class="side-nav-dot" style="background: var(--muted-2)"></span>
            <span class="side-nav-label">全部日程</span>
          </a>
          <a
            v-for="c in calendars"
            :key="c.id"
            class="side-nav"
            :class="{ on: activeCalId === c.id }"
            href="#"
            :aria-label="'只看' + c.name"
            @click.prevent="activeCalId = activeCalId === c.id ? null : c.id"
          >
            <span class="side-nav-dot" :style="{ background: c.color }"></span>
            <span class="side-nav-label">{{ c.name }}</span>
          </a>
        </div>

        <div class="card" style="padding:12px">
          <div class="side-nav-group sc-rail-head">
            <span>当日日程</span>
            <n-tag size="tiny" :bordered="false">{{ dayList.length }}</n-tag>
          </div>
          <div
            v-for="e in dayList"
            :key="e.id"
            class="sc-side-row"
            :class="{ 'focus-flash': isFocused(e) }"
            :data-focus-id="e.id"
            :data-focus-at="String(e.instanceAt ?? e.startAt)"
            @click="openEvent(e)"
          >
            <span class="dotc" :style="{ background: e.calendarColor || 'var(--primary)', marginTop: '6px' }"></span>
            <div style="flex:1;min-width:0">
              <div style="font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{{ e.title }}</div>
              <div style="font-size:11px;color:var(--muted)">{{ fmtRange(e) }}{{ e.place ? ' · ' + e.place : '' }}</div>
            </div>
          </div>
          <n-empty v-if="!dayList.length" size="small" description="当日暂无日程" style="padding:16px 0" />
        </div>
      </aside>

      <section v-if="viewMode === 'week'" class="sc-week-wrap">
      <section class="sc-week" aria-label="本周">
        <button
          v-for="d in weekDays"
          :key="d.ts"
          type="button"
          class="sc-wk"
          :class="{ on: d.isSelected, today: d.isToday }"
          @click="pickWeekDay(d)"
        >
          <span class="wd">{{ d.label }}</span>
          <b>{{ d.day }}</b>
          <span class="marks"><i v-for="n in 3" :key="n" :class="{ on: n <= Math.min(d.count, 3) }"></i></span>
        </button>
      </section>

      <div class="sc-day-note">
        <span>{{ dayTitle }} · 北京时间 GMT+8</span>
      </div>

      <div class="sc-timeline">
        <div class="sc-tl-inner" :style="{ height: timelineTotalHeight + 'px' }">
          <div class="sc-tl-labels">
            <time v-for="h in timelineHours" :key="h" :style="{ height: ROW_H + 'px' }">{{ pad2(h) }}:00</time>
          </div>
          <div class="sc-tl-track" @dblclick="onTrackDblclick">
            <div v-if="nowTop !== null" class="sc-now" :style="{ top: nowTop + 'px' }"><span>{{ nowLabel }}</span></div>
            <article
              v-for="e in dayList"
              :key="e.id + '-' + (e.instanceAt ?? e.startAt)"
              class="sc-ev"
              :class="[eventStatus(e).cls, { on: selected && selected.id === e.id }]"
              :style="{ top: eventTop(e) + 'px', height: eventHeight(e) + 'px' }"
              @click="openEvent(e)"
            >
              <span class="t">{{ fmtTime(e.instanceAt ?? e.startAt) }}</span>
              <div class="b">
                <h3>{{ e.title }}</h3>
                <p>{{ e.place || '未填写地点' }} · {{ Math.round((e.endAt - e.startAt) / 60000) }} 分钟</p>
              </div>
              <span class="st"><i></i>{{ eventStatus(e).text }}</span>
            </article>
            <div v-if="!dayList.length" class="sc-day-empty">这一天还没有日程<br><span>双击空白处新建</span></div>
          </div>
        </div>
      </div>

      <div class="sc-tl-foot"><span>双击空白处新建日程</span><span>{{ dayDurationText }}</span></div>
    </section>

      <section v-else class="card sc-month-main">
        <!--
          月视图自写 7 列网格（AGENTS.md 1.1.1 降级第 4 级）：n-calendar 的周名只渲染在
          第一行 7 个单元格内部（Calendar.mjs:280），主题键里没有「非本月 / 今日」的文字色
          （styles/light.mjs:24-45），#default 插槽只承载事件条、换不掉日期与周名。
          三级（主题 / 插槽 / 同类组件）都压不住列标题与三态，故自写紧凑月网格。
        -->
        <div class="sc-cal-head">
          <div class="sc-cal-title">{{ monthLabel }}</div>
          <div class="sc-cal-nav">
            <n-button size="tiny" quaternary aria-label="上一个月" title="上一个月" @click="shiftMonth(-1)">
              <template #icon><svg viewBox="0 0 24 24"><use href="#i-chev-l" /></svg></template>
            </n-button>
            <n-button size="tiny" quaternary aria-label="下一个月" title="下一个月" @click="shiftMonth(1)">
              <template #icon><svg viewBox="0 0 24 24"><use href="#i-chev-r" /></svg></template>
            </n-button>
          </div>
        </div>
        <div class="sc-cal-week">
          <div v-for="w in WEEK_LABELS" :key="w" class="sc-cal-wd">{{ w }}</div>
        </div>
        <div class="sc-cal-grid">
          <div
            v-for="c in monthCells"
            :key="c.ts"
            class="sc-cal-cell"
            :class="{ 'is-out': !c.inMonth, 'is-sel': c.isSelected }"
            @click="pickDay(c)"
          >
            <div class="sc-cal-day" :class="{ 'is-today': c.isToday }">{{ c.day }}</div>
            <div class="sc-cal-evs">
              <div
                v-for="e in c.events.slice(0, 3)"
                :key="e.id + '-' + (e.instanceAt ?? e.startAt)"
                class="sc-month-chip"
                :class="[colorOf(e), { 'focus-flash': isFocused(e) }]"
                :data-focus-id="e.id"
                :data-focus-at="String(e.instanceAt ?? e.startAt)"
                @click.stop="openEvent(e)"
              >
                <b>{{ fmtTime(e.instanceAt ?? e.startAt) }} {{ e.title }}</b>
              </div>
              <span v-if="c.events.length > 3" class="sc-cal-more">+{{ c.events.length - 3 }}</span>
            </div>
          </div>
        </div>
      </section>

      
    </div>

    <n-drawer v-model:show="showDrawer" class="sc-drawer" :width="424" :mask="false" placement="right" :style="{ top: 'var(--topbar-h)', height: 'calc(100vh - var(--topbar-h))' }">
      <n-drawer-content v-if="selected" :title="selected.title" closable :native-scrollbar="false">
        <div>
          <div class="field"><span class="k">时间</span><span class="v">{{ fmtDateFull(selected) }} {{ fmtRange(selected) }}</span></div>
          <div class="field"><span class="k">地点</span><span class="v">{{ selected.place || '—' }}</span></div>
          <div class="field"><span class="k">日历分类</span><span class="v"><span class="dotc" :style="{ background: selected.calendarColor || '#2563eb' }"></span>{{ selected.calendarName || '—' }}</span></div>
          <div class="field"><span class="k">提醒</span><span class="v">提前 {{ selected.remindMin }} 分钟</span></div>
          <div class="field"><span class="k">重复</span><span class="v">{{ recurText(selected.recurRule) }}</span></div>
          <div style="margin-top:14px">
            <div class="k" style="font-size:12px;margin-bottom:6px">备注</div>
            <n-input type="textarea" :value="selected.note || ''" :autosize="{ minRows: 3 }" placeholder="补充说明" @blur="saveNote(($event.target as HTMLTextAreaElement).value)" />
          </div>
        </div>
        <template #footer>
          <n-space style="width:100%">
            <n-button type="primary" size="small" @click="$router.push('/pomodoro')">开始专注</n-button>
            <n-button size="small" @click="selected && openEdit(selected)">编辑</n-button>
            <n-button size="small" @click="toTodo">转为待办</n-button>
            <n-button size="small" type="error" quaternary @click="removeEvent(selected)">删除</n-button>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-modal v-model:show="showModal" preset="card" :title="editingId ? '编辑日程' : '新建日程'" style="width:520px">
      <div>
        <n-form label-placement="left" label-width="56" size="medium">
          <n-form-item label="标题"><n-input v-model:value="form.title" placeholder="添加标题" style="width:100%" /></n-form-item>
          <n-form-item label="开始">
            <n-date-picker v-model:value="form.startAt" type="datetime" clearable style="width:100%" placeholder="选择开始时间" @update:value="recheck" />
          </n-form-item>
          <n-form-item label="结束">
            <n-date-picker v-model:value="form.endAt" type="datetime" clearable style="width:100%" placeholder="选择结束时间" @update:value="recheck" />
          </n-form-item>
          <n-form-item label="地点"><n-input v-model:value="form.place" placeholder="会议室 / 线上" /></n-form-item>
          <n-form-item label="分组"><n-select v-model:value="form.calendarId" :options="calOptions" placeholder="选择分组" /></n-form-item>
          <n-form-item label="提醒"><n-select v-model:value="form.remindMin" :options="remindOptions" /></n-form-item>
          <n-form-item label="重复"><n-select v-model:value="form.recurRule" :options="recurOptions" /></n-form-item>
          <n-form-item label="备注"><n-input v-model:value="form.note" type="textarea" placeholder="补充说明" /></n-form-item>
        </n-form>
        <div v-if="conflicts.length" style="padding:8px 12px;border-radius:8px;background:var(--accent-soft);border:1px solid var(--accent-border);font-size:12px;color:var(--accent)">{{ conflicts.join('；') }}</div>
      </div>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button size="small" @click="showModal = false; editingId = null">取消</n-button>
          <n-button size="small" type="primary" @click="save">保存</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 分组管理：改名 / 新增 / 删除；默认分组只能改名，删除时日程迁移到它 -->
    <n-modal v-model:show="showCalManage" preset="card" title="分组管理" style="width:420px">
      <div class="lm-rows">
        <div v-for="c in calendars" :key="c.id" class="lm-row">
          <template v-if="editingCalId === c.id">
            <n-input v-model:value="calDraftName" size="small" placeholder="分组名称" @keyup.enter="saveCalName(c)" />
            <div class="lm-row-actions">
              <n-button size="tiny" type="primary" @click="saveCalName(c)">保存</n-button>
              <n-button size="tiny" @click="cancelEditCal">取消</n-button>
            </div>
          </template>
          <template v-else>
            <span class="dotc" :style="{ background: c.color }"></span>
            <span class="lm-name">{{ c.name }}</span>
            <n-tag v-if="c.isDefault" size="tiny" round>默认</n-tag>
            <!-- 默认分组恒显示（新建日程默认落到它），所以开关只读；其余分组可随时隐藏 -->
            <n-switch
              :value="c.isDefault ? true : c.visible"
              size="small"
              :disabled="c.isDefault"
              :title="c.isDefault ? '默认分组始终显示' : c.visible ? '在日程页显示' : '已在日程页隐藏'"
              @update:value="(v: boolean) => setCalVisible(c, v)"
            />
            <div class="lm-row-actions">
              <n-button text size="tiny" @click="startEditCal(c)">改名</n-button>
              <n-button v-if="!c.isDefault" text size="tiny" @click="confirmRemoveCal(c)">删除</n-button>
            </div>
          </template>
        </div>
      </div>
      <div class="lm-add">
        <n-input v-model:value="newCalName" size="small" placeholder="新分组名称，回车新增" @keyup.enter="addCal" />
        <n-button size="small" type="primary" :disabled="!newCalName.trim()" @click="addCal">新增分组</n-button>
      </div>
    </n-modal>
  </PageHead>
  </div>
</template>


