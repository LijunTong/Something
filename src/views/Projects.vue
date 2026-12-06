<script setup lang="ts">
// 项目页：一个入口，两种视图（看板 / 项目）。
// 看板：项目任务按四列展示，拖拽换列即改状态；项目：卡片网格 + 详情面板。
// 项目任务可以与待办、日程建立 0..1 关联，状态与时间双向同步由 Rust 侧 project 域负责，
// 这里只负责发起调用并把结果合并回本地状态。
import { computed, onActivated, onBeforeUnmount, onDeactivated, onMounted, ref, watch } from 'vue'
import type { DropdownOption } from 'naive-ui'
import { useRoute, useRouter } from 'vue-router'
import {
  NButton, NModal, NForm, NFormItem, NInput, NSelect, NDatePicker, NInputNumber, NDropdown,
  NColorPicker, NConfigProvider, darkTheme, useMessage, useDialog
} from 'naive-ui'
import { graphiteTheme } from '@/theme/graphite'
import PageHead from '@/components/PageHead.vue'
import TaskBoard from '@/components/project/TaskBoard.vue'
import ProjectPanel from '@/components/project/ProjectPanel.vue'
import ProjectTaskDrawer from '@/components/project/ProjectTaskDrawer.vue'
import { bridge, call, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { ProjectBoardColumn, ProjectRow, ProjectTagRow, ProjectTaskRow } from '@/types/api'
import '@/styles/cards.css'
import '@/styles/projects.css'

const route = useRoute()
const router = useRouter()
const message = useMessage()
const dialog = useDialog()

const emptyColumns: ProjectBoardColumn[] = ['待办', '进行中', '已阻塞', '已完成'].map((status) => ({ status, tasks: [] }))

const tab = ref<'board' | 'projects'>((route.query.tab === 'board' ? 'board' : 'projects'))
const loading = ref(false)
const boardLoading = ref(false)
const columns = ref<ProjectBoardColumn[]>(emptyColumns)
const projects = ref<ProjectRow[]>([])
const detail = ref<ProjectRow | null>(null)
/** 项目详情弹窗：页面只留卡片网格，详情与任务列表都在弹窗里 */
const detailShow = ref(false)
const detailLoading = ref(false)
/** 勾选完成前的状态，取消勾选时还原（已完成 → 待办/进行中/已阻塞） */
const lastUndoneStatus = ref<Record<string, string>>({})
/** 快速添加与勾选完成都要防连点：回车按住会重复建任务，连点复选框会发两次相反的状态 */
const quickAdding = ref(false)
const togglingTasks = new Set<string>()
const filterProject = ref<string | null>(null)
const filterTag = ref<string | null>(null)
const onlyOverdue = ref(false)
const allDone = ref(false)
const tags = ref<ProjectTagRow[]>([])
/** 项目 tab 的「只看逾期」：按后端聚合的 overdueCount 过滤，不用再拉一次详情 */
const visibleProjects = computed(() =>
  onlyOverdue.value ? projects.value.filter((p) => (p.overdueCount || 0) > 0) : projects.value
)

/** 项目视图的状态分段：进行中 = 未归档且未完成 */
const projFilter = ref<'active' | 'all' | 'archived'>('active')
const filteredProjects = computed(() => {
  const list = projects.value.filter((p) => {
    if (projFilter.value === 'archived') return !!p.archivedAt
    if (projFilter.value === 'active') return !p.archivedAt && p.status !== '已完成'
    return !p.archivedAt
  })
  return list.slice().sort((a, b) => {
    const da = a.dueDate || '9999-12-31'
    const db = b.dueDate || '9999-12-31'
    if (da !== db) return da.localeCompare(db)
    return a.sort - b.sort
  })
})
const projectStats = computed(() => {
  const ongoing = projects.value.filter((p) => !p.archivedAt && p.status !== '已完成')
  const archived = projects.value.filter((p) => !!p.archivedAt)
  const left = ongoing.reduce((n, p) => n + Math.max(0, p.taskCount - p.doneCount - p.canceledCount), 0)
  const avg = ongoing.length ? Math.round(ongoing.reduce((n, p) => n + p.progress, 0) / ongoing.length) : 0
  const weekDone = projects.value.filter((p) => !p.archivedAt).reduce((n, p) => n + (p.weekDone ?? 0), 0)
  return { ongoing: ongoing.length, archived: archived.length, left, avg, weekDone }
})
function projectStyle(p: ProjectRow): Record<string, string> | undefined {
  return p.color ? { '--c': p.color } : undefined
}
function dueShort(p: ProjectRow): string {
  if (!p.dueDate) return '未设目标日'
  return '目标 ' + p.dueDate.replace(/-/g, '/').slice(5)
}
/** 卡片脚注：最近更新时间，超过一天只显示天数 */
function updatedShort(p: ProjectRow): string {
  if (!p.updatedAt) return ''
  const diff = Math.max(0, Date.now() - p.updatedAt)
  if (diff < 3_600_000) return '刚刚更新'
  if (diff < 86_400_000) return Math.floor(diff / 3_600_000) + ' 小时前更新'
  return Math.floor(diff / 86_400_000) + ' 天前更新'
}
function projectMenu(p: ProjectRow): DropdownOption[] {
  const items: DropdownOption[] = [{ label: '打开详情', key: 'open' }, { label: '编辑项目', key: 'edit' }]
  if (p.archivedAt) items.push({ label: '取消归档', key: 'unarchive' })
  else items.push({ label: '归档', key: 'archive' })
  items.push({ type: 'divider', key: 'd1' })
  items.push({ label: '删除项目', key: 'remove' })
  return items
}
function onProjectMenu(p: ProjectRow, key: string | number) {
  if (key === 'open') onSelect(p)
  else if (key === 'edit') openProjectEdit(p)
  else if (key === 'archive') onArchive(p, false)
  else if (key === 'unarchive') onArchive(p, true)
  else if (key === 'remove') onRemoveProject(p)
}
/** 看板的项目下拉与快速添加只列未归档项目 */
const activeProjects = computed(() => projects.value.filter((p) => !p.archivedAt))
/**
 * 任务抽屉的项目下拉：以未归档项目为主，但要把抽屉当前指向的项目补回来。
 * 项目归档后 activeProjects 里没有它，n-select 匹配不到 value 就会直接回显原始 id
 * （proj_18ec…），所以这里按 projects（includeArchived 拉过）补齐当前项。
 */
const drawerProjects = computed(() => {
  const list = activeProjects.value.map((p) => ({ id: p.id, name: p.name, dueDate: p.dueDate }))
  const curId = drawerProjectId.value
  if (!curId || list.some((x) => x.id === curId)) return list
  const cur = projects.value.find((p) => p.id === curId)
  if (cur) list.push({ id: cur.id, name: cur.name, dueDate: cur.dueDate })
  return list
})

/* ---------- 读取 ---------- */
async function loadProjects() {
  if (!hasBridge()) return
  try {
    const r = await call(() => bridge().project.list({ includeArchived: true }), { items: [] } as { items: ProjectRow[] })
    projects.value = r.items
  } catch (e) {
    log.exception('projects.list', e)
    message.error('读取项目失败：' + ((e as Error).message || '未知错误'))
  }
}

async function loadBoard() {
  if (!hasBridge()) return
  boardLoading.value = true
  try {
    const r = await call(
      () =>
        bridge().project.board({
          projectId: filterProject.value || undefined,
          allDone: allDone.value,
          onlyOverdue: onlyOverdue.value,
          tagId: filterTag.value || undefined
        }),
      { columns: emptyColumns, projects: [] } as { columns: ProjectBoardColumn[]; projects: ProjectRow[] }
    )
    columns.value = r.columns
    // 看板只返回未归档项目；项目页的卡片网格要连归档一起按进度排序，
    // 所以这里不再拿看板结果覆盖 projects（那是 loadProjects 的职责）。
  } catch (e) {
    log.exception('projects.board', e)
    message.error('读取看板失败：' + ((e as Error).message || '未知错误'))
  } finally {
    boardLoading.value = false
  }
}

async function loadTags() {
  if (!hasBridge()) return
  try {
    const r = await call(() => bridge().project.tags(), { items: [] } as { items: ProjectTagRow[] })
    tags.value = r.items
  } catch (e) {
    log.exception('projects.tags', e)
  }
}

async function loadDetail(id: string): Promise<ProjectRow | null> {
  if (!hasBridge()) return null
  detailLoading.value = true
  try {
    const row = await call(() => bridge().project.get({ id }), null as ProjectRow | null)
    if (row) detail.value = row
    for (const t of row?.tasks || []) {
      if (t.status !== '已完成' && t.status !== '已取消') lastUndoneStatus.value[t.id] = t.status
    }
    return row
  } catch (e) {
    log.exception('projects.get', e)
    message.error('读取项目详情失败：' + ((e as Error).message || '未知错误'))
    return null
  } finally {
    detailLoading.value = false
  }
}

/** 项目内任务变动后：网格统计、看板列、弹窗里的任务列表一起刷新 */
async function afterTaskChange(projectId: string) {
  await Promise.all([loadProjects(), loadBoard()])
  if (detailShow.value && detail.value?.id === projectId) await loadDetail(projectId)
}

async function refreshAll() {
  loading.value = true
  try {
    await Promise.all([loadProjects(), loadBoard(), loadTags()])
    if (detail.value) await loadDetail(detail.value.id)
  } finally {
    loading.value = false
  }
}

async function onCreateTag(name: string): Promise<string> {
  const color = ['#0f766e', '#b45309', '#7c3aed', '#0369a1', '#be123c'][tags.value.length % 5]
  try {
    const r = await call(() => bridge().project.createTag({ name, color }), null)
    if (r && r.tag) {
      if (r.created) tags.value = [...tags.value, r.tag]
      return r.tag.id
    }
  } catch (e) {
    log.exception('projects.createTag', e)
    message.error('创建标签失败：' + ((e as Error).message || '未知错误'))
  }
  return ''
}

async function onRenameTag(tag: ProjectTagRow, name: string) {
  const next = name.trim()
  if (!next || next === tag.name) return
  try {
    const row = await call(() => bridge().project.updateTag({ id: tag.id, name: next }), null as ProjectTagRow | null)
    if (!row) return
    tags.value = tags.value.map((t) => (t.id === row.id ? { ...t, ...row } : t))
    message.success('标签已改名')
    await afterTagChange()
  } catch (e) {
    log.exception('projects.updateTag', e)
    message.error('标签改名失败：' + ((e as Error).message || '未知错误'))
  }
}

async function onRemoveTag(tag: ProjectTagRow) {
  try {
    await call(() => bridge().project.removeTag({ id: tag.id }), false)
    tags.value = tags.value.filter((t) => t.id !== tag.id)
    if (filterTag.value === tag.id) filterTag.value = null
    message.success('标签已删除')
    await afterTagChange()
  } catch (e) {
    log.exception('projects.removeTag', e)
    message.error('删除标签失败：' + ((e as Error).message || '未知错误'))
  }
}

/** 标签改动会反映到卡片与任务行，统一刷新列表与当前详情 */
async function afterTagChange() {
  await Promise.all([loadProjects(), loadBoard()])
  if (detail.value) await loadDetail(detail.value.id)
}

/* ---------- 看板交互 ---------- */
/** 拖拽先本地生效，落库失败再回滚，避免拖完等一个来回 */
async function onMove(task: ProjectTaskRow, status: string) {
  const snapshot = columns.value.map((c) => ({ status: c.status, tasks: c.tasks.slice() }))
  const from = columns.value.find((c) => c.tasks.some((t) => t.id === task.id))
  const to = columns.value.find((c) => c.status === status)
  if (!from || !to) return
  from.tasks = from.tasks.filter((t) => t.id !== task.id)
  to.tasks = [Object.assign({}, task, { status }), ...to.tasks]
  try {
    await call(() => bridge().project.moveTask({ id: task.id, status }))
    if (detail.value && detail.value.id === task.projectId) await loadDetail(task.projectId)
    await loadProjects()
  } catch (e) {
    columns.value = snapshot
    log.exception('projects.move', e)
    message.error('移动失败，已回滚：' + ((e as Error).message || '未知错误'))
  }
}

/** 项目目标日期是本地日期字符串，任务截止默认落在当天 23:59 */
function projectDueMs(p: ProjectRow | null | undefined): number | null {
  const date = p?.dueDate
  if (!date) return null
  const [y, m, d] = date.split('-').map(Number)
  if (!y || !m || !d) return null
  return new Date(y, m - 1, d, 23, 59, 0, 0).getTime()
}

async function onCreateTask(projectId: string, title: string) {
  const text = title.trim()
  if (!text || quickAdding.value) return
  const project = projects.value.find((x) => x.id === projectId) || (detail.value?.id === projectId ? detail.value : null)
  quickAdding.value = true
  try {
    // 快速添加继承项目目标日期，避免任务建出来没有截止时间
    await call(() => bridge().project.createTask({ projectId, title: text, dueAt: projectDueMs(project) }))
    await afterTaskChange(projectId)
  } catch (e) {
    log.exception('projects.createTask', e)
    message.error('添加任务失败：' + ((e as Error).message || '未知错误'))
  } finally {
    quickAdding.value = false
  }
}

/** 勾选完成 / 取消完成：取消时还原到勾选前的状态，同步待办与日程 */
async function onToggleTask(task: ProjectTaskRow, done: boolean) {
  if (togglingTasks.has(task.id)) return
  togglingTasks.add(task.id)
  if (done && task.status !== '已完成') lastUndoneStatus.value[task.id] = task.status
  const target = done ? '已完成' : lastUndoneStatus.value[task.id] || '待办'
  const previous = task.status
  task.status = target
  try {
    await call(() => bridge().project.moveTask({ id: task.id, status: target }))
    await afterTaskChange(task.projectId)
  } catch (e) {
    task.status = previous
    log.exception('projects.move', e)
    message.error((done ? '标记完成失败：' : '取消完成失败：') + ((e as Error).message || '未知错误'))
  } finally {
    togglingTasks.delete(task.id)
  }
}

/* ---------- 任务抽屉 ---------- */
const drawerShow = ref(false)
const drawerTask = ref<ProjectTaskRow | null>(null)
const drawerProjectId = ref('')
/** 新建任务时的默认截止：跟着项目目标日期走，编辑已有任务时为空 */
const drawerDefaultDue = ref<number | null>(null)
/** 从项目明细打开时项目只读（置灰），顶部「新建任务」可自由选项目 */
const drawerLocked = ref(false)

function openTaskCreate() {
  const pid = filterProject.value || detail.value?.id || projects.value[0]?.id
  openTaskCreateFor(pid || '', false)
}

/** 从项目弹窗里点「详细添加」时锁定当前项目；顶部「新建任务」传 false 可自由选 */
function openTaskCreateFor(pid: string, locked = true) {
  if (!pid) {
    message.warning('先建一个项目')
    return
  }
  drawerTask.value = null
  drawerProjectId.value = pid
  drawerLocked.value = locked
  drawerDefaultDue.value = projectDueMs(projects.value.find((p) => p.id === pid) || (detail.value?.id === pid ? detail.value : null))
  drawerShow.value = true
}

/** 抽屉里换项目：新建任务的默认截止跟着新项目走；任务保存后按新项目刷新 */
function onDrawerProjectChange(pid: string) {
  drawerProjectId.value = pid
  const p = projects.value.find((x) => x.id === pid)
  if (!p && detail.value?.id !== pid) return
  drawerDefaultDue.value = projectDueMs(p || detail.value)
}

function openTaskEdit(task: ProjectTaskRow) {
  drawerTask.value = task
  drawerProjectId.value = task.projectId
  drawerLocked.value = false
  drawerDefaultDue.value = null
  drawerShow.value = true
}

async function onTaskSave(payload: Record<string, unknown>, editing: ProjectTaskRow | null) {
  try {
    if (editing) await call(() => bridge().project.updateTask(payload as never))
    else await call(() => bridge().project.createTask(payload as never))
    const pid = typeof payload.projectId === 'string' ? payload.projectId : drawerProjectId.value
    drawerProjectId.value = pid
    drawerShow.value = false
    await afterTaskChange(pid)
    message.success(editing ? '任务已保存' : '任务已创建')
  } catch (e) {
    log.exception('projects.saveTask', e)
    message.error('保存失败：' + ((e as Error).message || '未知错误'))
  }
}

/** 删除任务统一在这里确认：看板与项目详情的「删除任务」都落到这一个弹窗 */
function onRemoveTask(task: ProjectTaskRow) {
  const linked: string[] = []
  if (task.hasTodo) linked.push('待办')
  if (task.hasSchedule) linked.push('日程')
  const tail = linked.length ? '，已关联的' + linked.join('与') + '也会一起删除。' : '。'
  dialog.warning({
    title: '删除任务',
    content: '「' + task.title + '」会被删除' + tail,
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        await call(() => bridge().project.removeTask({ id: task.id }))
        await afterTaskChange(task.projectId)
        message.success('任务已删除')
      } catch (e) {
        log.exception('projects.removeTask', e)
        message.error('删除失败：' + ((e as Error).message || '未知错误'))
      }
    }
  })
}

/* ---------- 转待办 / 转日程 / 解除关联 ---------- */
async function afterLinkChange(task: ProjectTaskRow) {
  await afterTaskChange(task.projectId)
}

async function onConvertTodo(task: ProjectTaskRow) {
  try {
    await call(() => bridge().project.convertToTodo({ id: task.id }))
    message.success('已转为待办，之后在待办页完成也会同步回项目任务')
    await afterLinkChange(task)
  } catch (e) {
    log.exception('projects.convertTodo', e)
    message.error('转待办失败：' + ((e as Error).message || '未知错误'))
  }
}

async function onConvertSchedule(task: ProjectTaskRow) {
  try {
    const r = await call(() => bridge().project.convertToSchedule({ id: task.id }), {
      scheduleId: '',
      todoId: null as string | null,
      schedule: null,
      task
    })
    message.success(r.scheduleId ? '已转为日程，时间改日程会同步回任务' : '已转为日程')
    await afterLinkChange(task)
  } catch (e) {
    log.exception('projects.convertSchedule', e)
    message.error('转日程失败：' + ((e as Error).message || '未知错误'))
  }
}

async function onUnlink(task: ProjectTaskRow, what: 'todo' | 'schedule') {
  try {
    await call(() => bridge().project.unlink({ id: task.id, what }))
    message.success(what === 'todo' ? '已解除待办关联' : '已解除日程关联')
    await afterLinkChange(task)
  } catch (e) {
    log.exception('projects.unlink', e)
    message.error('解除关联失败：' + ((e as Error).message || '未知错误'))
  }
}

/* ---------- 项目增删改 ---------- */
const projectModal = ref(false)
const projectSaving = ref(false)
const editingProject = ref<ProjectRow | null>(null)
const PROJECT_STATUS = ['规划中', '进行中', '暂停', '已完成']
const PRIORITY = ['高', '中', '低', '无']
const pform = ref({
  name: '', description: '', status: '规划中', priority: '中', color: null as string | null,
  progressMode: 'auto' as 'auto' | 'manual', progressManual: 0,
  startDate: null as number | null, dueDate: null as number | null
})

/** 新项目默认用当前强调色，避免颜色选择器空值显示棋盘格 */
function defaultProjectColor(): string | null {
  const v = getComputedStyle(document.documentElement).getPropertyValue('--primary').trim()
  return v || null
}

function openProjectCreate() {
  editingProject.value = null
  pform.value = {
    name: '', description: '', status: '规划中', priority: '中', color: defaultProjectColor(),
    progressMode: 'auto', progressManual: 0, startDate: null, dueDate: null
  }
  projectModal.value = true
}

function openProjectEdit(p: ProjectRow) {
  editingProject.value = p
  pform.value = {
    name: p.name,
    description: p.description,
    status: PROJECT_STATUS.includes(p.status) ? p.status : '规划中',
    priority: PRIORITY.includes(p.priority) ? p.priority : '中',
    color: p.color || defaultProjectColor(),
    progressMode: p.progressMode,
    progressManual: p.progressManual,
    startDate: p.startDate ? Date.parse(p.startDate) : null,
    dueDate: p.dueDate ? Date.parse(p.dueDate) : null,
  }
  projectModal.value = true
}

function isoDate(ts: number | null): string | null {
  if (!ts) return null
  const d = new Date(ts)
  return d.getFullYear() + '-' + String(d.getMonth() + 1).padStart(2, '0') + '-' + String(d.getDate()).padStart(2, '0')
}

async function submitProject() {
  const name = pform.value.name.trim()
  if (!name) {
    message.warning('项目名不能为空')
    return
  }
  // 起止日期是项目排期与任务默认截止的来源，新建/编辑都不允许留空或倒挂
  if (!pform.value.startDate || !pform.value.dueDate) {
    message.warning('请选择开始日期和目标日期')
    return
  }
  if (pform.value.dueDate < pform.value.startDate) {
    message.warning('目标日期不能早于开始日期')
    return
  }
  projectSaving.value = true
  const payload = {
    name,
    description: pform.value.description.trim(),
    status: pform.value.status,
    priority: pform.value.priority,
    color: pform.value.color,
    progressMode: pform.value.progressMode,
    progressManual: pform.value.progressManual,
    startDate: isoDate(pform.value.startDate),
    dueDate: isoDate(pform.value.dueDate)
  }
  const isNew = !editingProject.value
  try {
    if (editingProject.value) {
      await call(() => bridge().project.update({ id: editingProject.value!.id, ...payload }))
    } else {
      await call(() => bridge().project.create(payload))
    }
    projectModal.value = false
    // 新建完成后落到项目 tab，用户能立即看到刚建的卡片；编辑则停留在原来的视图
    if (isNew) tab.value = 'projects'
    await Promise.all([loadProjects(), loadBoard(), loadTags()])
    if (detail.value && editingProject.value) await loadDetail(detail.value.id)
    message.success(editingProject.value ? '项目已保存' : '项目已创建')
  } catch (e) {
    log.exception('projects.save', e)
    message.error('保存项目失败：' + ((e as Error).message || '未知错误'))
  } finally {
    projectSaving.value = false
  }
}

async function onArchive(p: ProjectRow, archived: boolean) {
  try {
    await call(() => (archived ? bridge().project.unarchive({ id: p.id }) : bridge().project.archive({ id: p.id })))
    await Promise.all([loadProjects(), loadBoard(), loadTags()])
    if (detail.value && detail.value.id === p.id) await loadDetail(p.id)
    message.success(archived ? '已取消归档' : '已归档')
  } catch (e) {
    log.exception('projects.archive', e)
    message.error('操作失败：' + ((e as Error).message || '未知错误'))
  }
}

function onRemoveProject(p: ProjectRow) {
  dialog.warning({
    title: '删除项目',
    content: '「' + p.name + '」和它的 ' + p.taskCount + ' 条项目任务会被删除；已转成待办的任务会保留，只解除关联。',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        await call(() => bridge().project.remove({ id: p.id }))
        if (detail.value && detail.value.id === p.id) {
          detail.value = null
          detailShow.value = false
        }
        await Promise.all([loadProjects(), loadBoard(), loadTags()])
        message.success('项目已删除')
      } catch (e) {
        log.exception('projects.remove', e)
        message.error('删除失败：' + ((e as Error).message || '未知错误'))
      }
    }
  })
}

/** 点卡片：先拿列表里的聚合数据顶上，同时拉详情（任务列表） */
function onSelect(p: ProjectRow) {
  detail.value = p
  detailShow.value = true
  void loadDetail(p.id)
  router.replace({ query: { ...route.query, tab: 'projects', project: p.id } })
}

/** 弹窗关闭：清掉 URL 里的 project，并刷新网格统计，保证关闭后状态同步 */
function onDetailShow(v: boolean) {
  detailShow.value = v
  if (v) return
  detail.value = null
  if ('project' in route.query) {
    const q = { ...route.query }
    delete q.project
    router.replace({ query: q })
  }
  void Promise.all([loadProjects(), loadBoard()])
}

/* ---------- 生命周期 ---------- */
let off: (() => void) | null = null

/**
 * 深链参数：?project=<id> 打开详情、?new=1 打开新建表单、?tab=projects 切到项目视图。
 * 页面被 KeepAlive 缓存后 onMounted 只跑一次，必须抽出来给路由 query 的 watch 复用。
 */
async function applyRouteQuery() {
  const id = route.query.project
  if (typeof id === 'string' && id) {
    if (tab.value !== 'projects') tab.value = 'projects'
    detailShow.value = true
    // 深链指向的项目可能已被删除：读不到就关掉弹窗并清掉 query，别留一个空壳
    const row = await loadDetail(id)
    if (!row) onDetailShow(false)
  }
  // 命令面板「新建项目」走 ?new=1：进来就弹表单
  if (route.query.new === '1') openProjectCreate()
  const t = route.query.tab
  if ((t === 'board' || t === 'projects') && tab.value !== t) tab.value = t
}

onMounted(async () => {
  await refreshAll()
  await applyRouteQuery()
})

// 第二次进入走缓存，onMounted 不会再跑：跟着 query 变化重新处理深链。
watch(() => [route.query.project, route.query.new], () => { void applyRouteQuery() })
watch(() => route.query.tab, (t) => {
  if ((t === 'board' || t === 'projects') && tab.value !== t) tab.value = t
})

/** 数据订阅随激活状态挂卸：缓存页隐藏时不该继续刷新看板与详情 */
function bindDataChanged() {
  if (!hasBridge()) return
  off?.()
  off = bridge().onDataChanged((p) => {
    if (p.domain === 'project') {
      void loadProjects()
      void loadBoard()
      if (detail.value) void loadDetail(detail.value.id)
    }
  })
}
onActivated(bindDataChanged)
onDeactivated(() => {
  if (off) { off(); off = null }
})
onBeforeUnmount(() => {
  if (off) { off(); off = null }
})

watch([filterProject, allDone, onlyOverdue, filterTag], () => {
  void loadBoard()
})
watch(tab, (v) => {
  router.replace({ query: { ...route.query, tab: v } })
})

const subtitle = computed(() => {
  const s = projectStats.value
  return '在建 ' + s.ongoing + ' 个项目 · 剩余 ' + s.left + ' 个任务 · 平均进度 ' + s.avg + '%'
})
</script>

<template>
  <n-config-provider :theme="darkTheme" :theme-overrides="graphiteTheme">
    <div class="proj-page proj-graphite">
  <PageHead back large>
    <template #crumb><RouterLink to="/">首页</RouterLink><span class="sl">/</span><span>{{ $route.meta.title }}</span></template>
    <template #subtitle>{{ subtitle }}</template>
    <template #actions>
      <n-button size="medium" @click="openTaskCreate">新建任务</n-button>
      <n-button size="medium" type="primary" @click="openProjectCreate">新建项目</n-button>
    </template>

    <div class="proj-topbar">
      <div class="proj-view-seg" role="tablist" aria-label="项目视图">
        <button type="button" :class="{ on: tab === 'projects' }" @click="tab = 'projects'">项目</button>
        <button type="button" :class="{ on: tab === 'board' }" @click="tab = 'board'">看板</button>
      </div>
      <div v-if="tab === 'projects'" class="proj-status-tabs" role="tablist" aria-label="项目状态">
        <button type="button" :class="{ on: projFilter === 'active' }" @click="projFilter = 'active'">进行中 <b>{{ projectStats.ongoing }}</b></button>
        <button type="button" :class="{ on: projFilter === 'all' }" @click="projFilter = 'all'">全部 <b>{{ projects.length - projectStats.archived }}</b></button>
        <button type="button" :class="{ on: projFilter === 'archived' }" @click="projFilter = 'archived'">已归档 <b>{{ projectStats.archived }}</b></button>
      </div>
      <span v-if="tab === 'projects'" class="proj-sort-hint">按目标日期排序</span>
    </div>

    <template v-if="tab === 'projects'">
      <div class="proj-summary">
        <div class="proj-sum"><b>{{ projectStats.ongoing }}</b><span>进行中项目</span></div>
        <div class="proj-sum"><b>{{ projectStats.weekDone }}</b><span>本周完成</span></div>
        <div class="proj-sum"><b>{{ projectStats.left }}</b><span>剩余任务</span></div>
        <div class="proj-sum"><b>{{ projectStats.avg }}%</b><span>平均进度</span></div>
      </div>

      <div class="proj-page-grid">
        <article
          v-for="p in filteredProjects"
          :key="p.id"
          class="proj-item"
          :class="{ archived: !!p.archivedAt }"
          :style="projectStyle(p)"
          @click="onSelect(p)"
        >
          <div class="proj-item-h">
            <span class="proj-swatch" :style="p.color ? { background: p.color } : undefined" />
            <h2>{{ p.name }}</h2>
            <div class="proj-item-menu" @click.stop>
              <n-dropdown trigger="click" :options="projectMenu(p)" @select="(k: string | number) => onProjectMenu(p, k)">
                <button type="button" class="proj-more" aria-label="更多"><svg class="i" width="16" height="16"><use href="#i-more" /></svg></button>
              </n-dropdown>
            </div>
          </div>
          <p class="proj-desc">{{ p.description || '还没有说明，打开项目补充目标与范围。' }}</p>
          <div class="proj-meta">
            <span class="proj-tag">{{ p.archivedAt ? '已归档' : p.status }}</span>
            <span class="dot">·</span>
            <span>{{ p.priority }}优先级</span>
            <span class="dot">·</span>
            <span :class="{ late: p.overdueCount }">{{ p.archivedAt ? '只读' : dueShort(p) }}</span>
          </div>
          <div class="proj-prog">
            <span class="proj-track"><i :style="{ width: p.progress + '%' }" /></span>
            <span class="proj-pct">{{ p.progress }}%</span>
          </div>
          <div class="proj-item-foot">
            <span class="proj-tasks"><b>{{ p.doneCount }}</b> 个已完成 · {{ Math.max(0, p.taskCount - p.doneCount - p.canceledCount) }} 个待办</span>
            <span class="proj-updated">{{ updatedShort(p) }}</span>
            <button type="button" class="proj-open" @click.stop="onSelect(p)">打开项目 <span aria-hidden="true">→</span></button>
          </div>
        </article>

        <button v-if="projFilter !== 'archived'" type="button" class="proj-new" @click="openProjectCreate">
          <svg class="i" width="18" height="18"><use href="#i-plus" /></svg>
          <span>新建项目</span>
          <small>从名称、目标日期与进度方式开始</small>
        </button>
      </div>

      <div v-if="!filteredProjects.length" class="proj-empty">
        <svg class="i" width="26" height="26"><use href="#i-folder" /></svg>
        <p>{{ projFilter === 'archived' ? '归档里还没有项目' : '还没有项目，先建一个吧' }}</p>
        <n-button v-if="projFilter !== 'archived'" size="small" @click="openProjectCreate">新建项目</n-button>
      </div>
    </template>

    <task-board
      v-else
      :columns="columns"
      :projects="activeProjects"
      :loading="boardLoading"
      :filter-project="filterProject"
      :only-overdue="onlyOverdue"
      :all-done="allDone"
      :tags="tags"
      :filter-tag="filterTag"
      @update:filter-project="(v: string | null) => (filterProject = v)"
      @update:filter-tag="(v: string | null) => (filterTag = v)"
      @update:only-overdue="(v: boolean) => (onlyOverdue = v)"
      @update:all-done="(v: boolean) => (allDone = v)"
      @move="onMove"
      @edit="openTaskEdit"
      @remove="onRemoveTask"
      @convert-todo="onConvertTodo"
      @convert-schedule="onConvertSchedule"
      @unlink="onUnlink"
    />

    <project-panel
      :show="detailShow"
      :detail="detail"
      :loading="detailLoading"
      :adding-quick="quickAdding"
      @update:show="onDetailShow"
      @edit-project="openProjectEdit"
      @archive="(p: ProjectRow) => onArchive(p, !!p.archivedAt)"
      @remove="onRemoveProject"
      @add-task="(t: string) => detail && onCreateTask(detail.id, t)"
      @add-task-detailed="() => detail && openTaskCreateFor(detail.id)"
      @toggle-task="onToggleTask"
      @edit-task="openTaskEdit"
      @remove-task="onRemoveTask"
      @convert-todo="onConvertTodo"
      @convert-schedule="onConvertSchedule"
      @unlink="onUnlink"
    />

    <project-task-drawer
      v-model:show="drawerShow"
      :task="drawerTask"
      :project-id="drawerProjectId"
      :default-due-at="drawerDefaultDue"
      :projects="drawerProjects"
      :project-locked="drawerLocked"
      :tags="tags"
      :create-tag="onCreateTag"
      @project-change="onDrawerProjectChange"
      @rename-tag="onRenameTag"
      @remove-tag="onRemoveTag"
      @save="onTaskSave"
    />

    <n-modal v-model:show="projectModal" preset="card" title="项目" class="proj-modal" :bordered="false">
      <n-form label-placement="top" size="small">
        <n-form-item label="项目名" required>
          <n-input v-model:value="pform.name" placeholder="例如：工作站移植" />
        </n-form-item>
        <div class="proj-form-row">
          <n-form-item label="状态">
            <n-select v-model:value="pform.status" :options="PROJECT_STATUS.map((s) => ({ label: s, value: s }))" />
          </n-form-item>
          <n-form-item label="优先级">
            <n-select v-model:value="pform.priority" :options="PRIORITY.map((s) => ({ label: s, value: s }))" />
          </n-form-item>
        </div>
        <div class="proj-form-row">
          <n-form-item label="颜色">
            <!-- 项目色是用户数据，触发器里用一颗色点回显，避免取色器默认把整块按钮涂成纯色 -->
            <n-color-picker v-model:value="pform.color" :show-alpha="false" :modes="['hex']">
              <template #trigger="scope">
                <n-button size="small" :ref="scope.ref" @click="scope.onClick">
                  <span class="proj-color-dot" :style="{ background: pform.color || undefined }" />
                  <span class="proj-color-hex">{{ pform.color || '选颜色' }}</span>
                </n-button>
              </template>
            </n-color-picker>
          </n-form-item>
          <n-form-item label="进度方式">
            <n-select
              v-model:value="pform.progressMode"
              :options="[{ label: '按完成比例', value: 'auto' }, { label: '手动填写', value: 'manual' }]"
            />
          </n-form-item>
        </div>
        <n-form-item v-if="pform.progressMode === 'manual'" label="手动进度（0-100）">
          <n-input-number v-model:value="pform.progressManual" :min="0" :max="100" class="proj-num" />
        </n-form-item>
        <div class="proj-form-row">
          <n-form-item label="开始日期" required>
            <n-date-picker v-model:value="pform.startDate" type="date" class="proj-date-picker" />
          </n-form-item>
          <n-form-item label="目标日期" required>
            <n-date-picker v-model:value="pform.dueDate" type="date" class="proj-date-picker" />
          </n-form-item>
        </div>
        <n-form-item label="说明">
          <n-input v-model:value="pform.description" type="textarea" :autosize="{ minRows: 2, maxRows: 5 }" placeholder="这个项目要交付什么" />
        </n-form-item>
      </n-form>
      <template #footer>
        <div class="proj-modal-foot">
          <n-button size="small" @click="projectModal = false">取消</n-button>
          <n-button size="small" type="primary" :loading="projectSaving" @click="submitProject">保存</n-button>
        </div>
      </template>
    </n-modal>
  </PageHead>
    </div>
  </n-config-provider>
</template>

