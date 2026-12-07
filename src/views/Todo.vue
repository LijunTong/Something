<script setup lang="ts">
import { ref, computed, onActivated, onBeforeUnmount, onDeactivated, onMounted, watch } from 'vue'
import {
  useMessage, useDialog,
  NButton, NInput, NSelect, NCheckbox, NEmpty, NSpin, NAlert,
  NModal, NForm, NFormItem, NTag, NDrawer, NDrawerContent, NSpace, NTooltip, NDatePicker, NText, NPopover,
  NDropdown, NSwitch
} from 'naive-ui'
import type { DropdownOption } from 'naive-ui'
import { useRouter } from 'vue-router'
import { useAppStore } from '@/stores/app'
import PageHead from '@/components/PageHead.vue'
import AppTabs from '@/components/ui/AppTabs.vue'
import type { TabItem } from '@/components/ui/types'
import type { TodoRow, TodoListRow, ScheduleRow, PlanMeta, Priority } from '@/types/api'
import { QUADRANTS, QUADRANT_HINT, DEFAULT_QUADRANT, quadrantOf, quadrantFrom, isImportant, isUrgent, quadrantOptions } from '@/lib/priority'
import { call, bridge, plain, hasBridge } from '@/lib/ipc'
import { isTypingTarget, matchesCombo } from '@/lib/shortcut'
import { log } from '@/lib/logger'
import { useFocusQuery } from '@/composables/useFocusQuery'
import '@/styles/side-nav.css'
import '@/styles/todo.css'

const store = useAppStore()
const router = useRouter()
const message = useMessage()
const dialog = useDialog()

type SmartFilter = '今天' | '本周' | '未完成'
// 默认选中「今天」，与原型一致；收件箱选项已去掉
const smart = ref<SmartFilter | null>('今天')
const activeListId = ref<string | null>(null)
const filter = ref<'全部' | '未完成' | '重要' | '紧急' | '有截止时间' | '已完成'>('全部')
/** 列表 / 四象限 两个视图，数据源同为 visible（智能清单 + 清单 + 筛选三层叠加） */
const view = ref<'list' | 'quad'>('list')
const selectedId = ref<string | null>(null)
const quickTitle = ref('')
const showModal = ref(false)
const showDetail = ref(false)
const loading = ref(false)
// Agent 计划条：当前清单被 MCP 写入过时，显示来源、轮次与进度
const planMeta = ref<PlanMeta | null>(null)
let offPlan: (() => void) | null = null
async function refreshPlanMeta() {
  const id = activeListId.value
  if (!id) { planMeta.value = null; return }
  planMeta.value = await call(() => bridge().project.planMeta({ listId: id }), null as PlanMeta | null)
}
const fmtPlanAt = (ts: number) => new Date(ts).toLocaleString('zh-CN', { hour12: false })
// 深链定位：仪表盘点某条待办 → /todo?focus=<id>，落地后打开详情并把该行滚到中间
const {
  focusId: focusKey,
  hint: hint,
  highlight: highlightId,
  locate: locateFocus,
  miss: missFocus,
  dismiss: dismissHint
} = useFocusQuery()

interface Draft {
  title: string
  listId: string | null
  priority: Priority
  dueAt: number | null
  remindText: string
  labelsText: string
  note: string
}
/** 新建默认今天：截止时间给到今天 23:59。这里内联算日期，不能调用 startOfToday()——
    它声明在下面且本函数在模块初始化时就被调用，会撞上暂时性死区。 */
const blankDraft = (): Draft => {
  const dayEnd = new Date()
  dayEnd.setHours(23, 59, 59, 0)
  return { title: '', listId: null, priority: DEFAULT_QUADRANT, dueAt: dayEnd.getTime(), remindText: '10', labelsText: '', note: '' }
}
const draft = ref<Draft>(blankDraft())
/** 为空表示新建；有值表示正在编辑这条待办 */
const editingId = ref<string | null>(null)

const priorityOptions = quadrantOptions()
const remindOptions = [
  { label: '不提醒', value: '0' },
  { label: '提前 5 分钟', value: '5' },
  { label: '提前 10 分钟', value: '10' },
  { label: '提前 30 分钟', value: '30' },
  { label: '提前 1 小时', value: '60' }
]
const listOptions = computed(() => store.todoLists.map((l) => ({ label: l.name, value: l.id })))
const filters: Array<'全部' | '未完成' | '重要' | '紧急' | '有截止时间' | '已完成'> = ['全部', '未完成', '重要', '紧急', '有截止时间', '已完成']
const filterOpen = ref(false)

/** 快捷键：N 新建任务（组合键可在设置里改） */
function onShortcut(e: KeyboardEvent) {
  if (isTypingTarget(e.target)) return
  const map = store.settings?.shortcuts
  if (showModal.value || showDetail.value || showSubtaskModal.value) return
  if (matchesCombo(e, map?.newTodo || 'N')) {
    e.preventDefault()
    draft.value = blankDraft()
    draft.value.listId = pickListId()
    showModal.value = true
    return
  }
}
/* 全局快捷键与数据订阅：页面被 KeepAlive 缓存，onBeforeUnmount 不会再跑，
   必须在 onActivated / onDeactivated 成对挂载与卸载，否则离开页面后按 N 仍会弹新建框。 */

const now = () => Date.now()
const startOfToday = () => { const d = new Date(); d.setHours(0, 0, 0, 0); return d.getTime() }
const endOfWeek = () => {
  const d = new Date(); d.setHours(23, 59, 59, 999)
  const add = (7 - ((d.getDay() + 6) % 7) - 1) * 86400000
  return d.getTime() + add
}

/** 智能清单 + 清单 + 筛选 三层叠加后的结果 */
const visible = computed<TodoRow[]>(() => {
  let rows = store.todos
  if (activeListId.value) rows = rows.filter((t) => t.listId === activeListId.value)
  if (smart.value === '今天') rows = rows.filter((t) => t.dueAt !== null && t.dueAt < startOfToday() + 86400000)
  else if (smart.value === '本周') rows = rows.filter((t) => t.dueAt !== null && t.dueAt <= endOfWeek())
  else if (smart.value === '未完成') rows = rows.filter((t) => t.status !== '已完成')
  if (filter.value === '未完成') rows = rows.filter((t) => t.status !== '已完成')
  else if (filter.value === '已完成') rows = rows.filter((t) => t.status === '已完成')
  if (filter.value === '重要') rows = rows.filter((t) => isImportant(t.priority))
  if (filter.value === '紧急') rows = rows.filter((t) => isUrgent(t.priority))
  if (filter.value === '有截止时间') rows = rows.filter((t) => t.dueAt !== null)
  return rows
})

/* 智能清单：视图（列表/四象限）用 line tab，状态用 pill tab，两页同一规范 */
const smartTab = computed({
  get: () => smart.value ?? '全部',
  set: (v: string) => { smart.value = v === '全部' ? null : (v as SmartFilter) }
})
const VIEW_TABS: TabItem[] = [
  { key: 'list', label: '列表' },
  { key: 'quad', label: '四象限' }
]
const viewTab = computed({
  get: () => view.value,
  set: (v: string) => { view.value = v === 'quad' ? 'quad' : 'list' }
})

/** 列表分组：逾期 / 今天 / 以后；组内按截止时间排 */
const groups = computed(() => {
  const endToday = startOfToday() + 86_399_999
  const overdue: TodoRow[] = []
  const today: TodoRow[] = []
  const later: TodoRow[] = []
  for (const t of visible.value) {
    if (t.status !== '已完成' && t.dueAt !== null && t.dueAt < now()) overdue.push(t)
    else if (t.dueAt !== null && t.dueAt <= endToday) today.push(t)
    else later.push(t)
  }
  const byDue = (a: TodoRow, b: TodoRow) => (a.dueAt ?? Infinity) - (b.dueAt ?? Infinity)
  return [
    { key: 'overdue', title: '逾期', items: overdue.sort(byDue) },
    { key: 'today', title: '今天', items: today.sort(byDue) },
    { key: 'later', title: '以后', items: later.sort(byDue) }
  ].filter((g) => g.items.length > 0)
})

/* ---------- 四象限视图 ---------- */
/** 每格只取当前筛选结果里落在该象限的条目 */
// 四象限默认展示全部未完成待办（不受清单外的视图限制），但左侧「今天 / 本周」与筛选
// 同样生效：选了智能清单就按那份日期范围收窄，和列表视图口径一致。
const quadBase = computed<TodoRow[]>(() => {
  let rows = store.todos
  // 智能清单已无「已完成」档：四象限恒为未完成口径
  rows = rows.filter((t) => t.status !== '已完成')
  if (smart.value === '今天') rows = rows.filter((t) => t.dueAt !== null && t.dueAt < startOfToday() + 86400000)
  else if (smart.value === '本周') rows = rows.filter((t) => t.dueAt !== null && t.dueAt <= endOfWeek())
  if (activeListId.value) rows = rows.filter((t) => t.listId === activeListId.value)
  if (filter.value === '重要') rows = rows.filter((t) => isImportant(t.priority))
  if (filter.value === '紧急') rows = rows.filter((t) => isUrgent(t.priority))
  if (filter.value === '有截止时间') rows = rows.filter((t) => t.dueAt !== null)
  return rows
})
const quadTodos = (q: Priority) => quadBase.value.filter((t) => quadrantOf(t.priority) === q)
/** 详情抽屉里独立勾选的开关分别绑到哪两个布尔上 */
const quadOf = (t: TodoRow | null) => quadrantOf(t?.priority)

const draggingId = ref<string | null>(null)
const overQuadrant = ref<Priority | null>(null)

function onDragStart(t: TodoRow, ev: DragEvent) {
  draggingId.value = t.id
  if (ev.dataTransfer) {
    ev.dataTransfer.effectAllowed = 'move'
    ev.dataTransfer.setData('text/plain', t.id)
  }
}

function onDragEnd() {
  draggingId.value = null
  overQuadrant.value = null
}

async function onDrop(q: Priority, ev: DragEvent) {
  ev.preventDefault()
  const id = ev.dataTransfer?.getData('text/plain') || draggingId.value
  overQuadrant.value = null
  draggingId.value = null
  if (!id) return
  const t = store.todos.find((x) => x.id === id)
  if (!t || quadrantOf(t.priority) === q) return
  try {
    await store.updateTodo({ id, priority: q })
    message.success('已移到「' + q + '」')
  } catch (e) {
    log.exception('todo.moveQuadrant', e)
    message.error('移动失败：' + ((e as Error).message || '未知错误'))
  }
}

/** 卡片菜单：拖拽之外的键盘/触屏替代 */
function quadMenu(t: TodoRow): DropdownOption[] {
  return QUADRANTS.map((q) => ({
    label: q,
    key: q,
    disabled: quadrantOf(t.priority) === q
  }))
}

async function onQuadMenu(t: TodoRow, key: string | number) {
  const q = quadrantOf(String(key))
  if (quadrantOf(t.priority) === q) return
  try {
    await store.updateTodo({ id: t.id, priority: q })
    message.success('已移到「' + q + '」')
  } catch (e) {
    log.exception('todo.moveQuadrant', e)
    message.error('移动失败：' + ((e as Error).message || '未知错误'))
  }
}

/** 详情抽屉改「重要 / 紧急」→ 组合成四象限值 */
async function setQuadrantFlag(t: TodoRow, which: 'important' | 'urgent', on: boolean) {
  const next = which === 'important' ? quadrantFrom(on, isUrgent(t.priority)) : quadrantFrom(isImportant(t.priority), on)
  if (next === quadrantOf(t.priority)) return
  try {
    await store.updateTodo({ id: t.id, priority: next })
    message.success('优先级已改为「' + next + '」')
  } catch (e) {
    log.exception('todo.setPriority', e)
    message.error((e as Error).message)
  }
}

const selected = computed(() => store.todos.find((t) => t.id === selectedId.value) ?? null)
const todayCount = computed(() => store.todos.filter((t) => t.status !== '已完成' && t.dueAt !== null && t.dueAt < startOfToday() + 86400000).length)
const doneCount = computed(() => store.todos.filter((t) => t.status === '已完成').length)
const notDoneCount = computed(() => store.todos.filter((t) => t.status !== '已完成').length)
const overdueCount = computed(() => store.todos.filter((t) => t.status !== '已完成' && t.dueAt !== null && t.dueAt < now()).length)
const allCount = computed(() => store.todos.length)
const weekCount = computed(() => store.todos.filter((t) => t.status !== '已完成' && t.dueAt !== null && t.dueAt <= endOfWeek()).length)
const smartItems = computed<TabItem[]>(() => [
  { key: '全部', label: '全部', count: allCount.value },
  { key: '今天', label: '今天', count: todayCount.value },
  { key: '本周', label: '即将到期', count: weekCount.value },
  { key: '未完成', label: '未完成', count: notDoneCount.value }
])
function listCount(id: string) {
  return store.todos.filter((t) => t.listId === id && t.status !== '已完成').length
}

function fmtDue(ts: number | null): string {
  if (!ts) return ''
  const d = new Date(ts)
  const today = new Date()
  const same = d.toDateString() === today.toDateString()
  const hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
  if (same) return '今天 ' + hm
  const diff = Math.round((new Date(ts).setHours(0,0,0,0) - new Date(today).setHours(0,0,0,0)) / 86400000)
  if (diff === -1) return '昨天 ' + hm
  if (diff > 0 && diff < 7) return '周' + ['日','一','二','三','四','五','六'][d.getDay()] + ' ' + hm
  return (d.getMonth() + 1) + '月' + d.getDate() + '日 ' + hm
}
const isOverdue = (t: TodoRow) => !!t.dueAt && t.dueAt < now() && t.status !== '已完成'

/** 提醒时间转成「提前 X 分钟」这类可读文案 */
function remindText(ts: number | null): string {
  if (!ts) return '不提醒'
  const t = selected.value
  if (t?.dueAt) {
    const diff = Math.round((t.dueAt - ts) / 60000)
    if (diff > 0) return '提前 ' + diff + ' 分钟'
  }
  return fmtDue(ts)
}

/** 关联日程标题：打开详情时按 scheduleId 现查一次 */
const scheduleTitles = ref<Record<string, string>>({})

async function withLoading<T>(fn: () => Promise<T>): Promise<T | undefined> {
  loading.value = true
  try { return await fn() }
  catch (e) { log.exception('todo', e); message.error((e as Error).message); return undefined }
  finally { loading.value = false }
}

async function quickAdd() {
  const title = quickTitle.value.trim()
  if (!title) return
  await withLoading(async () => {
    await store.addTodo(title, {
      listId: pickListId(),
      dueAt: startOfToday() + 86399000
    })
    quickTitle.value = ''
    message.success('任务已创建')
  })
}

async function onToggle(t: TodoRow) {
  await withLoading(async () => {
    await store.toggleTodo(t.id)
    message.success(t.status === '已完成' ? '已恢复' : '已完成')
  })
}

async function loadScheduleTitle(id: string | null) {
  if (!id || scheduleTitles.value[id]) return
  const rows = await call(() => bridge().schedule.range({ from: 0, to: 4102444800000 }), [] as ScheduleRow[])
  const hit = rows.find((s) => s.id === id)
  if (hit) scheduleTitles.value = { ...scheduleTitles.value, [id]: hit.title }
}

/** 已完成的任务只能查看：编辑、转日程、开始专注、删除都关掉 */
const readOnly = computed(() => selected.value?.status === '已完成')

function openTask(t: TodoRow) {
  selectedId.value = t.id
  showDetail.value = true
  void loadScheduleTitle(t.scheduleId)
}

/* ---------- 批量删除 ---------- */
const batchMode = ref(false)
const picked = ref<Set<string>>(new Set())
watch(view, (v) => {
  if (v === 'quad') { batchMode.value = false; picked.value = new Set() }
})

function toggleBatch() {
  batchMode.value = !batchMode.value
  picked.value = new Set()
}

const allPicked = computed(() => visible.value.length > 0 && visible.value.every((t) => picked.value.has(t.id)))
const somePicked = computed(() => visible.value.some((t) => picked.value.has(t.id)))

function togglePick(id: string, on: boolean) {
  const next = new Set(picked.value)
  if (on) next.add(id)
  else next.delete(id)
  picked.value = next
}

function togglePickAll(on: boolean) {
  picked.value = on ? new Set(visible.value.map((t) => t.id)) : new Set()
}

function askRemovePicked() {
  const ids = Array.from(picked.value)
  if (!ids.length) return
  dialog.warning({
    title: '删除待办',
    content: '将删除选中的 ' + ids.length + ' 条待办，删除后无法恢复（已关联的项目任务会解除关联）。',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        const r = await store.removeTodos(ids)
        message.success('已删除 ' + r.count + ' 条待办')
        picked.value = new Set()
        if (!visible.value.length) batchMode.value = false
      } catch (e) {
        log.exception('todo.removeMany', e)
        message.error('批量删除失败：' + ((e as Error).message || '未知错误'))
      }
    }
  })
}

/** 深链定位：先放开展清单一层筛选，再打开详情抽屉并滚动高亮目标行。 */
async function applyFocus(id: string): Promise<void> {
  const key = String(id || '')
  if (!key) return
  const t = store.todos.find((x) => x.id === key)
  if (!t) { missFocus(); return }
  // 目标可能被当前智能清单/清单挡住，深链时一律回到「全部清单 + 全部筛选」
  smart.value = null
  activeListId.value = null
  filter.value = '全部'
  openTask(t)
  const due = t.dueAt ? ' · 截止 ' + fmtDue(t.dueAt) : ''
  await locateFocus(key, '来自仪表盘：' + t.title + due)
}

function linkedScheduleTitle(id: string | null): string | null {
  if (!id) return null
  return scheduleTitles.value[id] ?? null
}

async function onToggleSubtask(id: string) {
  await withLoading(() => store.toggleSubtask(id))
}

/** 列表行内勾选子任务：不走整页 loading，避免勾一下复选框整个列表转圈 */
async function onToggleSubtaskInline(id: string) {
  try {
    await store.toggleSubtask(id)
  } catch (e) {
    log.exception('todo.toggleSubtask', e)
    message.error((e as Error).message)
  }
}

// Chromium 已移除 window.prompt，调用会抛 Illegal invocation，
// 这里改用 Naive UI 的输入弹窗。
const showSubtaskModal = ref(false)
const subtaskTitle = ref('')

function onAddSubtask() {
  if (!selected.value) return
  subtaskTitle.value = ''
  showSubtaskModal.value = true
}

async function saveSubtask() {
  const t = selected.value
  const title = subtaskTitle.value.trim()
  if (!t || !title) { message.warning('请输入子任务标题'); return }
  await withLoading(async () => {
    await store.addSubtask(t.id, title)
    showSubtaskModal.value = false
    message.success('子任务已添加')
  })
}

async function saveNote(v: string) {
  const t = selected.value
  if (!t) return
  await withLoading(async () => {
    await store.updateTodo({ id: t.id, note: v })
    message.success('备注已保存')
  })
}

/** 详情抽屉 → 编辑：把当前待办填进草稿，复用新建任务的表单 */
function openEdit(t: TodoRow) {
  const remind = t.remindAt && t.dueAt ? String(Math.max(0, Math.round((t.dueAt - t.remindAt) / 60000))) : '0'
  editingId.value = t.id
  draft.value = {
    title: t.title,
    listId: t.listId,
    priority: quadrantOf(t.priority),
    dueAt: t.dueAt,
    remindText: remindOptions.some((o) => o.value === remind) ? remind : '10',
    labelsText: (t.labels || []).join(', '),
    note: t.note || ''
  }
  showModal.value = true
}

/**
 * 草稿里的清单可能是「刚输入的新名字」而不是 id（n-select 的 tag 模式）：
 * 落库前统一解析，找不到就在后端建一条，名字相同则复用已有的那条。
 */
async function resolveDraftListId(): Promise<string | null> {
  const raw = draft.value.listId
  if (!raw) return null
  const text = String(raw).trim()
  if (!text) return null
  if (store.todoLists.some((l) => l.id === text)) return text
  const row = await store.createTodoList(text)
  return row ? row.id : null
}

/** 清单管理弹窗：列表增删改都在这里，侧栏只负责切换与计数 */
const showListManage = ref(false)
const newListName = ref('')
const editingListId = ref<string | null>(null)
const listDraftName = ref('')

/** 默认清单：改名可以，删除会被拦下；删除其它清单时它的待办迁到这里 */
const defaultList = computed(() => store.todoLists.find((l) => l.isDefault) || null)

/** 新建时的清单：优先默认清单；清单列表还没加载时返回 null，交给服务层兜底 */
function defaultListId(): string | null {
  return defaultList.value?.id ?? store.todoLists[0]?.id ?? null
}

/** 当前筛选的清单已被删除时退回默认清单，避免新建落到不存在的 listId */
function pickListId(): string | null {
  const cur = activeListId.value
  return cur && store.todoLists.some((l) => l.id === cur) ? cur : defaultListId()
}

function startEditList(l: TodoListRow) {
  editingListId.value = l.id
  listDraftName.value = l.name
}

function cancelEditList() {
  editingListId.value = null
  listDraftName.value = ''
}

async function saveListName(l: TodoListRow) {
  const name = listDraftName.value.trim()
  if (!name) { message.warning('请填写清单名称'); return }
  if (name === l.name) { cancelEditList(); return }
  try {
    const row = await store.updateTodoList(l.id, name)
    if (!row) { message.error('改名失败'); return }
    message.success('已把清单改名为「' + row.name + '」')
    cancelEditList()
  } catch (e) {
    message.error((e as Error).message)
  }
}

async function addList() {
  const name = newListName.value.trim()
  if (!name) { message.warning('请填写清单名称'); return }
  try {
    const row = await store.createTodoList(name)
    if (!row) { message.error('新增清单失败'); return }
    message.success('已新增清单「' + row.name + '」')
    newListName.value = ''
  } catch (e) {
    message.error((e as Error).message)
  }
}

/** 删除清单：待办不删，整体移到默认清单；有存量时先提示条数与去向 */
function confirmRemoveList(l: TodoListRow) {
  const affected = store.todos.filter((t) => t.listId === l.id).length
  const fallback = defaultList.value
  const fallbackName = fallback && fallback.id !== l.id ? fallback.name : '默认清单'
  dialog.warning({
    title: '删除清单',
    content: affected
      ? '「' + l.name + '」下还有 ' + affected + ' 条待办，删除清单后这些待办会移到「' + fallbackName + '」，不会被删除。确定删除？'
      : '确定删除清单「' + l.name + '」？',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        const res = await store.removeTodoList(l.id)
        if (!res) { message.error('删除清单失败'); return }
        if (activeListId.value === l.id) activeListId.value = res.defaultList ? res.defaultList.id : null
        if (draft.value.listId === l.id) draft.value.listId = res.defaultList ? res.defaultList.id : null
        if (selectedId.value && !store.todos.some((t) => t.id === selectedId.value)) {
          selectedId.value = null
          showDetail.value = false
        }
        message.success(res.count ? '已删除清单，' + res.count + ' 条待办已移到「' + (res.defaultList ? res.defaultList.name : '默认清单') + '」' : '已删除清单')
      } catch (e) {
        message.error((e as Error).message)
      }
    }
  })
}

async function saveDraft() {
  if (!draft.value.title.trim()) { message.warning('请填写任务标题'); return }
  const listId = await resolveDraftListId()
  if (editingId.value) {
    await withLoading(async () => {
      const dueAt = draft.value.dueAt
      const remindMin = Number(draft.value.remindText)
      const id = editingId.value as string
      await store.updateTodo({
        id,
        title: draft.value.title.trim(),
        listId,
        priority: draft.value.priority,
        dueAt,
        remindAt: dueAt && remindMin > 0 ? dueAt - remindMin * 60000 : null,
        labels: draft.value.labelsText.split(/[,，\s]+/).map((s) => s.trim()).filter(Boolean),
        note: draft.value.note || null
      })
      showModal.value = false
      editingId.value = null
      draft.value = blankDraft()
      message.success('已保存')
    })
    return
  }
  await withLoading(async () => {
    const dueAt = draft.value.dueAt
    const remindMin = Number(draft.value.remindText)
    await store.addTodo(draft.value.title.trim(), {
      listId,
      priority: draft.value.priority,
      dueAt,
      remindAt: dueAt && remindMin > 0 ? dueAt - remindMin * 60000 : null,
      labels: draft.value.labelsText.split(/[,，\s]+/).map((s) => s.trim()).filter(Boolean),
      note: draft.value.note || null
    })
    showModal.value = false
    draft.value = blankDraft()
    message.success('任务已创建')
  })
}

function confirmDelete(t: TodoRow) {
  dialog.warning({
    title: '删除任务',
    content: '确定删除「' + t.title + '」？',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      await withLoading(async () => {
        await store.removeTodo(t.id)
        showDetail.value = false
        selectedId.value = null
        message.success('已删除')
      })
    }
  })
}

/**
 * 待办 → 日程：同步标题、起止时间、分类、备注、关联待办 ID。
 * 有截止时间则以它为开始、默认 1 小时；没有则排在今天 9:30。
 */
async function toSchedule() {
  const t = selected.value
  if (!t) return

  // 没有截止时间就排到下一个整点半，避免落在一个已经过去的时间点
  const startAt = t.dueAt ?? Math.ceil(Date.now() / 1800000) * 1800000
  const endAt = startAt + 3600000
  // 待办清单映射到同名日程分类；对不上就落到第一个分类，避免产生无分类事件
  const cals = await call(() => bridge().schedule.calendars(), [] as Array<{ id: string; name: string }>)
  const matched = cals.find((c) => c.name === t.listName) || cals[0]

  try {
    const created = await call(() => bridge().schedule.create(plain({
      title: t.title,
      startAt,
      endAt,
      calendarId: matched ? matched.id : null,
      place: null,
      remindMin: 10,
      recurRule: null,
      note: t.note || null
    })), null as ScheduleRow | null)
    await store.updateTodo({ id: t.id, scheduleId: created ? created.id : null })
    message.success('已转为日程，开始时间 ' + fmtDue(startAt))
    showDetail.value = false
    if (created) void router.push('/schedule')
  } catch (e) {
    log.exception('todo.toSchedule', e)
    message.error('转换失败：' + (e as Error).message)
  }
}

/** 开始专注：把这条待办绑到番茄钟；已有专注在计时就不动它 */
async function startFocus() {
  const t = selected.value
  if (!t) return
  const st = await call(() => bridge().pomodoro.state(), null as { phase?: string } | null)
  if (st && st.phase && st.phase !== 'idle') {
    message.info('已有专注在计时，先结束它再开始新的')
    return
  }
  try {
    await call(() => bridge().pomodoro.start(plain({ taskId: t.id })), null)
    showDetail.value = false
    void router.push('/pomodoro')
  } catch (e) {
    log.exception('todo.startFocus', e)
    message.error('开始专注失败：' + (e as Error).message)
  }
}

// 清单可点击选中/再点取消，和智能清单分段叠加。
function pickList(id: string) {
  activeListId.value = activeListId.value === id ? null : id
}
function openCreate() {
  editingId.value = null
  draft.value = blankDraft()
  draft.value.listId = pickListId()
  showModal.value = true
}

onMounted(async () => {
  // 先等数据到位再定位：列表为空时找不到目标行，会误报「已不存在」
  try { await store.refreshTodos() } catch (e) { log.exception('todo.refresh', e) }
  await applyFocus(focusKey.value)
})

function bindPage() {
  window.addEventListener('keydown', onShortcut)
  if (!hasBridge()) return
  try {
    offPlan?.()
    offPlan = bridge().onDataChanged((p) => {
      if (p.domain === 'todo') void refreshPlanMeta()
    })
  } catch (e) {
    log.exception('todo.planSubscribe', e)
  }
}

function unbindPage() {
  window.removeEventListener('keydown', onShortcut)
  if (offPlan) { offPlan(); offPlan = null }
}

onActivated(bindPage)
onDeactivated(unbindPage)
onBeforeUnmount(unbindPage)

// 同一页面里再从仪表盘点另一条：组件被复用，onMounted 不会再跑
watch(focusKey, (v) => { void applyFocus(String(v || '')) })
// 切换清单时重取计划元信息；写入方（MCP）广播 todo 时也重取一次
watch(activeListId, () => { void refreshPlanMeta() })
</script>

<template>
  <div class="td-graphite">
  <PageHead back large>
    <template #crumb><a href="#/" @click.prevent="router.push('/')">首页</a><span>/</span><span>待办</span></template>
    <template #subtitle>{{ todayCount }} 项未完成 · 今日已完成 {{ doneCount }} 项 · 逾期 {{ overdueCount }} 项</template>
    <template #actions>
      <n-button type="primary" @click="openCreate">新建任务</n-button>
    </template>

    <n-alert v-if="hint" :type="hint.type" closable :bordered="false" class="focus-hint" @close="dismissHint">
      <div class="focus-hint-row">
        <span>{{ hint.text }}</span>
        <n-button text size="tiny" @click="dismissHint">清除定位</n-button>
      </div>
    </n-alert>

    <n-spin :show="loading">
      <div class="td-layout">
        <!-- 左栏：智能清单 + 我的清单 -->
        <aside class="td-side">
          <div class="side-nav-group td-rail-head">
            <span>我的清单</span>
            <n-button text size="tiny" @click="showListManage = true">清单管理</n-button>
          </div>
          <!-- 单选筛选与日程一致：默认全部待办，点清单只看该清单，再点一次回全部 -->
          <a class="side-nav" :class="{ on: activeListId === null }" href="#" @click.prevent="activeListId = null">
            <span class="side-nav-dot" style="background: var(--muted-2)"></span><span class="side-nav-label">全部待办</span>
            <span class="side-nav-count">{{ store.todoLists.reduce((s: number, l) => s + listCount(l.id), 0) }}</span>
          </a>
          <a v-for="l in store.todoLists" :key="l.id" class="side-nav" :class="{ on: activeListId === l.id }" href="#" @click.prevent="pickList(l.id)">
            <span class="side-nav-dot" :style="{ background: l.color || 'var(--muted-2)' }"></span><span class="side-nav-label">{{ l.name }}</span>
            <span class="side-nav-count">{{ listCount(l.id) }}</span>
          </a>
          <!-- 清单栏底部当日统计：复用页面副标题的数据，填充栏内空白 -->
          <div class="td-rail-foot">
            <span><b>{{ todayCount }}</b> 项未完成</span>
            <span v-if="overdueCount" class="warn"><b>{{ overdueCount }}</b> 项逾期</span>
          </div>
        </aside>

        <!-- 中栏：快速添加 + 筛选 + 任务列表 -->
        <section class="td-mid">

          <!-- Agent 计划条：只在当前清单有 project_plan 记录时出现，纯展示，不改写入逻辑 -->
          <div v-if="planMeta" class="td-plan">
            <div class="td-plan-head">
              <n-tag size="tiny" type="success">智能体计划</n-tag>
              <span class="td-plan-title">{{ planMeta.title || '未命名计划' }}</span>
              <n-text depth="3" class="td-plan-meta">第 {{ planMeta.revision }} 次写入 · {{ fmtPlanAt(planMeta.updatedAt) }}</n-text>
              <n-popover v-if="planMeta.summary" trigger="hover" placement="bottom-end">
                <template #trigger><n-button text size="tiny">摘要</n-button></template>
                <n-text>{{ planMeta.summary }}</n-text>
              </n-popover>
            </div>
            <div class="td-plan-sub">
              <n-text depth="3">已完成 {{ planMeta.done }}/{{ planMeta.total }}</n-text>
              <n-text v-if="planMeta.repoPath" depth="3" class="td-plan-repo">{{ planMeta.repoPath }}</n-text>
            </div>
          </div>
          <div class="td-quick">
            <n-input v-model:value="quickTitle" placeholder="快速添加任务，回车即可创建" @keyup.enter="quickAdd" />
            <n-button class="td-add" :disabled="!quickTitle.trim()" @click="quickAdd">添加</n-button>
          </div>

          <div class="ui-toolbar td-smart">
            <AppTabs v-model="viewTab" variant="line" :items="VIEW_TABS" aria-label="视图" />
            <AppTabs v-model="smartTab" variant="pill" :items="smartItems" aria-label="智能清单" />
            <div class="ui-toolbar-end">
              <div class="td-filter-wrap">
                <button class="ui-tool" type="button" title="筛选" :class="{ on: filter !== '全部' || filterOpen }" :aria-expanded="filterOpen" :aria-label="filter === '全部' ? '筛选' : '筛选：' + filter" @click.stop="filterOpen = !filterOpen">
                  <svg viewBox="0 0 24 24"><use href="#i-filter" /></svg>
                  <span v-if="filter !== '全部'">{{ filter }}</span>
                </button>
                <div v-if="filterOpen" class="td-menu-mask" @click="filterOpen = false"></div>
                <div v-if="filterOpen" class="td-filter-menu" role="menu" @keydown.esc="filterOpen = false">
                  <button v-for="f in filters" :key="f" type="button" role="menuitemradio" :aria-checked="filter === f" :class="{ on: filter === f }" @click="filter = f; filterOpen = false">
                    <span>{{ f }}</span>
                    <svg v-if="filter === f" viewBox="0 0 24 24"><use href="#i-check" /></svg>
                  </button>
                </div>
              </div>
              <button v-if="view === 'list'" class="ui-tool" type="button" :class="{ on: batchMode }" @click="toggleBatch">{{ batchMode ? '退出批量' : '批量' }}</button>
            </div>
          </div>

          <template v-if="view === 'list'">


          <div v-if="batchMode" class="td-batch">
            <n-checkbox :checked="allPicked" :indeterminate="somePicked && !allPicked" @update:checked="togglePickAll">全选</n-checkbox>
            <n-text depth="3">已选 {{ picked.size }} 条</n-text>
            <n-button size="tiny" type="error" secondary :disabled="!picked.size" @click="askRemovePicked">删除所选</n-button>
          </div>

          <div class="td-list">
            <section v-for="g in groups" :key="g.key" class="td-group-block">
            <div class="td-group-h">
              <span>{{ g.title }}</span>
              <b>{{ g.items.length }}</b>
            </div>
            <div
              v-for="t in g.items"
              :key="t.id"
              class="td-row"
              :class="{ done: t.status === '已完成', selected: t.id === selectedId, 'focus-flash': highlightId === t.id }"
              :data-focus-id="t.id"
              @click="batchMode ? togglePick(t.id, !picked.has(t.id)) : openTask(t)"
            >
              <div class="td-main">
                <div class="td-task">
                  <span v-if="batchMode" class="td-pick td-check-hit" @click.stop>
                    <n-checkbox :checked="picked.has(t.id)" @update:checked="(v: boolean) => togglePick(t.id, v)" />
                  </span>
                  <span class="td-check-hit" @click.stop><n-checkbox :checked="t.status === '已完成'" @update:checked="onToggle(t)" /></span>
                  <span class="td-title">{{ t.title }}</span>
                </div>
                <div v-if="t.listName || t.dueAt" class="td-meta">
                  <n-tag v-if="t.listName" size="tiny">{{ t.listName }}</n-tag>
                  <span v-if="t.listName && t.dueAt" class="td-meta-dot">·</span>
                  <span v-if="isOverdue(t)" class="td-due is-overdue">{{ fmtDue(t.dueAt) }}</span>
                  <span v-else-if="t.dueAt" class="td-due">{{ fmtDue(t.dueAt) }}</span>
                </div>
              </div>
              <span v-if="isImportant(t.priority) || isUrgent(t.priority)" class="td-tags">
                <n-tag v-if="isImportant(t.priority)" size="tiny" type="info">重</n-tag>
                <n-tag v-if="isUrgent(t.priority)" size="tiny" type="warning">急</n-tag>
              </span>
              <!-- 子待办：行内缩进列出，可直接勾选；容器吞掉点击，避免误开详情抽屉 -->
              <div v-if="t.subtasks.length" class="td-subs" @click.stop>
                <div v-for="s in t.subtasks" :key="s.id" class="td-sub-row">
                  <n-checkbox
                    size="small"
                    :checked="s.done"
                    :disabled="t.status === '已完成'"
                    @update:checked="onToggleSubtaskInline(s.id)"
                  />
                  <n-text :depth="s.done ? 3 : 1" :delete-line="s.done">{{ s.title }}</n-text>
                </div>
              </div>
            </div>
            </section>
            <div v-if="!visible.length" class="ui-empty">
              <n-empty description="这里还没有任务" />
            </div>
          </div>
          </template>

          <!-- 四象限：每格一个投放区，卡片可拖到别的格；点卡片改优先级 -->
          <template v-else>

            <div class="td-quad">
              <div
                v-for="q in QUADRANTS"
                :key="q"
                class="td-quad-cell"
                :class="['quad-' + (QUADRANTS.indexOf(q) + 1), { 'is-over': overQuadrant === q }]"
                @dragover.prevent="overQuadrant = q"
                @dragleave.self="overQuadrant = null"
                @drop.prevent="onDrop(q, $event)"
              >
                <div class="td-quad-head">
                  <span class="td-quad-name">{{ q }}</span>
                  <n-text depth="3" class="td-quad-hint">{{ QUADRANT_HINT[q] }}</n-text>
                  <span class="td-quad-count">{{ quadTodos(q).length }}</span>
                </div>
                <div class="td-quad-body" :class="{ 'is-empty': !quadTodos(q).length }">
                  <div
                    v-for="t in quadTodos(q)"
                    :key="t.id"
                    class="td-qcard"
                    :class="{ done: t.status === '已完成', 'is-dragging': draggingId === t.id }"
                    draggable="true"
                    @dragstart="onDragStart(t, $event)"
                    @dragend="onDragEnd"
                    @click="openTask(t)"
                  >
                    <div class="td-qcard-top">
                      <span class="td-check-hit" @click.stop><n-checkbox :checked="t.status === '已完成'" @update:checked="onToggle(t)" /></span>
                      <!-- 卡片是拖拽元素，Naive 的 tooltip 在拖拽过程中不会自动收起，这里用原生 title 补全被省略的标题 -->
                      <span class="td-qcard-title" :title="t.title">{{ t.title }}</span>
                      <span class="td-qcard-action" @click.stop>
                        <n-dropdown trigger="click" :options="quadMenu(t)" placement="bottom-end" @select="(k: string | number) => onQuadMenu(t, k)">
                          <n-button text size="tiny">移到</n-button>
                        </n-dropdown>
                      </span>
                    </div>
                    <div v-if="t.listName || t.dueAt" class="td-qcard-meta">
                      <span v-if="t.listName" class="td-qcard-chip">{{ t.listName }}</span>
                      <span
                        v-if="t.dueAt"
                        class="td-qcard-due"
                        :class="{ 'td-qcard-overdue': isOverdue(t) }"
                        :title="fmtDue(t.dueAt)"
                      >{{ fmtDue(t.dueAt) }}</span>
                    </div>
                  </div>
                  <div v-if="!quadTodos(q).length" class="td-quad-empty">拖到这里</div>
                </div>
              </div>
            </div>
          </template>
        </section>
      </div>
    </n-spin>

    <!-- 详情抽屉 -->
    <n-drawer v-model:show="showDetail" :width="400" placement="right" class="td-drawer" :style="{ top: 'var(--topbar-h)', height: 'calc(100vh - var(--topbar-h))' }">
      <n-drawer-content v-if="selected" :title="selected.title" closable :native-scrollbar="false">
        <template #header>
          <div style="display:flex;align-items:center;gap:8px;width:100%">
            <n-checkbox :checked="selected.status === '已完成'" @update:checked="onToggle(selected)" />
            <span style="flex:1">{{ selected.title }}</span>
          </div>
        </template>
        <div>
          <div class="field"><span class="k">清单</span><span class="v">{{ selected.listName || '—' }}</span></div>
          <div class="field">
            <span class="k">优先级</span>
            <span class="v td-quad-flags">
              <!-- n-switch 没有默认插槽，文字要放在外面 -->
              <span class="td-flag">
                <n-switch size="small" :value="isImportant(quadOf(selected))" :disabled="readOnly" @update:value="(v: boolean) => setQuadrantFlag(selected!, 'important', v)" />
                <span>重要</span>
              </span>
              <span class="td-flag">
                <n-switch size="small" :value="isUrgent(quadOf(selected))" :disabled="readOnly" @update:value="(v: boolean) => setQuadrantFlag(selected!, 'urgent', v)" />
                <span>紧急</span>
              </span>
              <n-tag size="tiny" round>{{ quadOf(selected) }}</n-tag>
            </span>
          </div>
          <div class="field"><span class="k">截止时间</span><span class="v">{{ fmtDue(selected.dueAt) || '无' }}</span></div>
          <div class="field"><span class="k">提醒</span><span class="v">{{ remindText(selected.remindAt) }}</span></div>
          <div class="field">
            <span class="k">标签</span>
            <span class="v">
              <n-tag v-for="lb in selected.labels" :key="lb" size="tiny" style="margin-left:4px">{{ lb }}</n-tag>
              <span v-if="!selected.labels.length" class="muted">无</span>
            </span>
          </div>
          <div class="field"><span class="k">关联日程</span><span class="v">{{ linkedScheduleTitle(selected.scheduleId) || '无' }}</span></div>
          <div class="field"><span class="k">已投入专注</span><span class="v">{{ Math.round(selected.focusSeconds / 60) }} 分钟</span></div>
          <div class="td-subtitle">子任务 {{ selected.subtasks.filter((s) => s.done).length }}/{{ selected.subtasks.length }}</div>
          <div v-for="s in selected.subtasks" :key="s.id" class="td-sub">
            <n-checkbox :checked="s.done" @update:checked="onToggleSubtask(s.id)" />
            <span>{{ s.title }}</span>
          </div>
          <n-button size="tiny" quaternary :disabled="readOnly" @click="onAddSubtask">+ 添加子任务</n-button>
          <div class="td-note">
            备注
            <n-input type="textarea" :value="selected.note || ''" :autosize="{ minRows: 3 }" :disabled="readOnly" placeholder="补充说明" @blur="saveNote(($event.target as HTMLTextAreaElement).value)" />
          </div>
        </div>
        <template #footer>
          <div class="td-actions">
            <n-text v-if="readOnly" depth="3">已完成的任务只能查看，取消勾选后可继续操作</n-text>
            <n-space style="width:100%">
              <n-button type="primary" size="small" :disabled="readOnly" @click="openEdit(selected)">编辑</n-button>
              <n-button size="small" :disabled="readOnly" @click="startFocus">开始专注</n-button>
              <n-button size="small" :disabled="readOnly" @click="toSchedule">转为日程</n-button>
              <n-button size="small" type="error" quaternary :disabled="readOnly" @click="confirmDelete(selected)">删除</n-button>
            </n-space>
          </div>
        </template>
      </n-drawer-content>
    </n-drawer>

    <!-- 新建子任务 -->
    <n-modal v-model:show="showSubtaskModal" preset="card" title="新建子任务" style="width:400px" class="td-modal">
      <n-form label-placement="left" label-width="56" size="small">
        <n-form-item label="标题">
          <n-input v-model:value="subtaskTitle" placeholder="子任务标题" @keyup.enter="saveSubtask" />
        </n-form-item>
      </n-form>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button size="small" @click="showSubtaskModal = false">取消</n-button>
          <n-button size="small" type="primary" @click="saveSubtask">保存</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 新建任务 -->
    <n-modal v-model:show="showModal" preset="card" :title="editingId ? '编辑任务' : '新建任务'" style="width:560px" class="td-modal">
      <div class="td-form">
        <label class="td-form-l" for="td-title">标题</label>
        <div class="td-form-c"><n-input id="td-title" v-model:value="draft.title" placeholder="任务标题" /></div>

        <!-- 清单既能选已有项，也能直接输入新名字：tag 模式把输入内容当作值，保存时再落库 -->
        <label class="td-form-l">清单</label>
        <div class="td-form-c">
          <n-select
            v-model:value="draft.listId"
            :options="listOptions"
            filterable
            tag
            clearable
            placeholder="选择或输入新清单，回车创建"
            style="width:100%"
          />
        </div>

        <label class="td-form-l">优先级</label>
        <div class="td-form-c"><n-select v-model:value="draft.priority" :options="priorityOptions" style="width:100%" /></div>

        <label class="td-form-l">截止</label>
        <div class="td-form-c">
          <n-date-picker v-model:value="draft.dueAt" type="datetime" clearable style="width:100%" placeholder="选择截止日期与时间" />
        </div>

        <label class="td-form-l">提醒</label>
        <div class="td-form-c"><n-select v-model:value="draft.remindText" :options="remindOptions" style="width:100%" /></div>

        <label class="td-form-l">标签</label>
        <div class="td-form-c"><n-input v-model:value="draft.labelsText" placeholder="工作, 紧急（逗号分隔）" /></div>

        <label class="td-form-l">备注</label>
        <div class="td-form-c"><n-input v-model:value="draft.note" type="textarea" placeholder="补充说明" /></div>
      </div>
      <template #footer>
        <div style="display:flex;justify-content:flex-end;gap:8px">
          <n-button size="small" @click="showModal = false">取消</n-button>
          <n-button size="small" type="primary" @click="saveDraft">保存</n-button>
        </div>
      </template>
    </n-modal>

    <!-- 清单管理：改名 / 新增 / 删除；默认清单只能改名，删除时待办迁移到它 -->
    <n-modal v-model:show="showListManage" preset="card" title="清单管理" style="width:420px" class="td-modal">
      <div class="lm-rows">
        <div v-for="l in store.todoLists" :key="l.id" class="lm-row">
          <template v-if="editingListId === l.id">
            <n-input v-model:value="listDraftName" size="small" placeholder="清单名称" @keyup.enter="saveListName(l)" />
            <div class="lm-row-actions">
              <n-button size="tiny" type="primary" @click="saveListName(l)">保存</n-button>
              <n-button size="tiny" @click="cancelEditList">取消</n-button>
            </div>
          </template>
          <template v-else>
            <span class="dotc" :style="{ background: l.color || 'var(--muted-2)' }"></span>
            <span class="lm-name">{{ l.name }}</span>
            <n-tag v-if="l.isDefault" size="tiny" round>默认</n-tag>
            <div class="lm-row-actions">
              <n-button text size="tiny" @click="startEditList(l)">改名</n-button>
              <n-button v-if="!l.isDefault" text size="tiny" @click="confirmRemoveList(l)">删除</n-button>
            </div>
          </template>
        </div>
      </div>
      <div class="lm-add">
        <n-input v-model:value="newListName" size="small" placeholder="新清单名称，回车新增" @keyup.enter="addList" />
        <n-button size="small" type="primary" :disabled="!newListName.trim()" @click="addList">新增清单</n-button>
      </div>
    </n-modal>
  </PageHead>
  </div>
</template>

