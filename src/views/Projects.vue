<script setup lang="ts">
// 项目页：一个入口，两种视图（看板 / 项目）。
// 看板：项目任务按四列展示，拖拽换列即改状态；项目：卡片网格 + 详情面板。
// 项目任务可以与待办、日程建立 0..1 关联，状态与时间双向同步由 Rust 侧 project 域负责，
// 这里只负责发起调用并把结果合并回本地状态。
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  NButton, NModal, NForm, NFormItem, NInput, NSelect, NDatePicker, NInputNumber, NTabs, NTabPane,
  NSpin, NEmpty, NTag, NColorPicker, useMessage, useDialog
} from 'naive-ui'
import Shell from '@/components/Shell.vue'
import TaskBoard from '@/components/project/TaskBoard.vue'
import ProjectGrid from '@/components/project/ProjectGrid.vue'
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

const tab = ref<'board' | 'projects'>((route.query.tab === 'projects' ? 'projects' : 'board'))
const loading = ref(false)
const boardLoading = ref(false)
const columns = ref<ProjectBoardColumn[]>(emptyColumns)
const projects = ref<ProjectRow[]>([])
const detail = ref<ProjectRow | null>(null)
const filterProject = ref<string | null>(null)
const filterTag = ref<string | null>(null)
const onlyOverdue = ref(false)
const allDone = ref(false)
const tags = ref<ProjectTagRow[]>([])
/** 项目 tab 的「只看逾期」：按后端聚合的 overdueCount 过滤，不用再拉一次详情 */
const visibleProjects = computed(() =>
  onlyOverdue.value ? projects.value.filter((p) => (p.overdueCount || 0) > 0) : projects.value
)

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
    // 看板顺带返回项目列表，用于筛选下拉与快速添加时的归属选择
    if (r.projects.length) projects.value = r.projects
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

async function loadDetail(id: string) {
  if (!hasBridge()) return
  try {
    detail.value = await call(() => bridge().project.get({ id }), null as ProjectRow | null)
  } catch (e) {
    log.exception('projects.get', e)
    message.error('读取项目详情失败：' + ((e as Error).message || '未知错误'))
  }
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

async function onCreateTask(projectId: string, title: string) {
  try {
    await call(() => bridge().project.createTask({ projectId, title }))
    await Promise.all([loadBoard(), loadProjects()])
    if (detail.value && detail.value.id === projectId) await loadDetail(projectId)
  } catch (e) {
    log.exception('projects.createTask', e)
    message.error('添加任务失败：' + ((e as Error).message || '未知错误'))
  }
}

/* ---------- 任务抽屉 ---------- */
const drawerShow = ref(false)
const drawerTask = ref<ProjectTaskRow | null>(null)
const drawerProjectId = ref('')

function openTaskCreate() {
  const pid = filterProject.value || detail.value?.id || projects.value[0]?.id
  if (!pid) {
    message.warning('先建一个项目')
    return
  }
  drawerTask.value = null
  drawerProjectId.value = pid
  drawerShow.value = true
}

function openTaskEdit(task: ProjectTaskRow) {
  drawerTask.value = task
  drawerProjectId.value = task.projectId
  drawerShow.value = true
}

async function onTaskSave(payload: Record<string, unknown>, editing: ProjectTaskRow | null) {
  try {
    if (editing) await call(() => bridge().project.updateTask(payload as never))
    else await call(() => bridge().project.createTask(payload as never))
    drawerShow.value = false
    await Promise.all([loadBoard(), loadProjects()])
    if (detail.value && detail.value.id === drawerProjectId.value) await loadDetail(drawerProjectId.value)
    message.success(editing ? '任务已保存' : '任务已创建')
  } catch (e) {
    log.exception('projects.saveTask', e)
    message.error('保存失败：' + ((e as Error).message || '未知错误'))
  }
}

async function onRemoveTask(task: ProjectTaskRow) {
  try {
    await call(() => bridge().project.removeTask({ id: task.id }))
    await Promise.all([loadBoard(), loadProjects()])
    if (detail.value && detail.value.id === task.projectId) await loadDetail(task.projectId)
  } catch (e) {
    log.exception('projects.removeTask', e)
    message.error('删除失败：' + ((e as Error).message || '未知错误'))
  }
}

/* ---------- 转待办 / 转日程 / 解除关联 ---------- */
async function afterLinkChange(task: ProjectTaskRow) {
  await Promise.all([loadBoard(), loadProjects()])
  if (detail.value && detail.value.id === task.projectId) await loadDetail(task.projectId)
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
  startDate: null as number | null, dueDate: null as number | null, repoPath: ''
})

function openProjectCreate() {
  editingProject.value = null
  pform.value = {
    name: '', description: '', status: '规划中', priority: '中', color: null,
    progressMode: 'auto', progressManual: 0, startDate: null, dueDate: null, repoPath: ''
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
    color: p.color,
    progressMode: p.progressMode,
    progressManual: p.progressManual,
    startDate: p.startDate ? Date.parse(p.startDate) : null,
    dueDate: p.dueDate ? Date.parse(p.dueDate) : null,
    repoPath: p.repoPath || ''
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
    dueDate: isoDate(pform.value.dueDate),
    repoPath: pform.value.repoPath.trim() || null
  }
  try {
    if (editingProject.value) {
      await call(() => bridge().project.update({ id: editingProject.value!.id, ...payload }))
    } else {
      await call(() => bridge().project.create(payload))
    }
    projectModal.value = false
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
        if (detail.value && detail.value.id === p.id) detail.value = null
        await Promise.all([loadProjects(), loadBoard(), loadTags()])
        message.success('项目已删除')
      } catch (e) {
        log.exception('projects.remove', e)
        message.error('删除失败：' + ((e as Error).message || '未知错误'))
      }
    }
  })
}

function onSelect(p: ProjectRow) {
  void loadDetail(p.id)
  detail.value = p
  router.replace({ query: { ...route.query, tab: 'projects', project: p.id } })
}

/* ---------- 生命周期 ---------- */
let off: (() => void) | null = null
onMounted(async () => {
  await refreshAll()
  const q = route.query.project
  if (typeof q === 'string' && q) {
    tab.value = 'projects'
    await loadDetail(q)
  }
  // 命令面板「新建项目」走 ?new=1：进来就弹表单
  if (route.query.new === '1') openProjectCreate()
  if (!hasBridge()) return
  // 待办、日程侧的改动会由主进程广播回来，看板跟着刷新（同步规则只在 Rust 侧实现一份）
  off = bridge().onDataChanged((p) => {
    if (p.domain === 'project') {
      void loadProjects()
      void loadBoard()
      if (detail.value) void loadDetail(detail.value.id)
    }
  })
})
onBeforeUnmount(() => {
  if (off) {
    off()
    off = null
  }
})

watch([filterProject, allDone, onlyOverdue, filterTag], () => {
  void loadBoard()
})
watch(tab, (v) => {
  router.replace({ query: { ...route.query, tab: v } })
})

const subtitle = computed(() => {
  const ongoing = projects.value.filter((p) => p.status !== '已完成' && !p.archivedAt).length
  const tasks = columns.value.reduce((n, c) => n + c.tasks.length, 0)
  return '在建 ' + ongoing + ' 个项目 · 看板 ' + tasks + ' 条任务'
})
</script>

<template>
  <Shell>
    <template #subtitle>{{ subtitle }}</template>
    <template #actions>
      <n-button size="medium" @click="openTaskCreate">新建任务</n-button>
      <n-button size="medium" type="primary" @click="openProjectCreate">新建项目</n-button>
    </template>

    <n-tabs v-model:value="tab" type="line" animated class="proj-tabs">
      <n-tab-pane name="board" tab="看板">
        <task-board
          :columns="columns"
          :projects="projects"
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
          @create="onCreateTask"
          @move="onMove"
          @edit="openTaskEdit"
          @remove="onRemoveTask"
          @convert-todo="onConvertTodo"
          @convert-schedule="onConvertSchedule"
          @unlink="onUnlink"
        />
      </n-tab-pane>

      <n-tab-pane name="projects" tab="项目">
        <n-spin :show="loading">
          <div class="proj-split" :class="{ 'has-detail': !!detail }">
            <div class="proj-split-main">
              <project-grid
                :projects="visibleProjects"
                :loading="loading"
                :columns="detail ? 1 : 3"
                @select="onSelect"
                @edit="openProjectEdit"
                @archive="(p: ProjectRow) => onArchive(p, false)"
                @unarchive="(p: ProjectRow) => onArchive(p, true)"
                @remove="onRemoveProject"
                @create="openProjectCreate"
              />
            </div>
            <div v-if="detail" class="proj-split-side">
              <project-panel
                :detail="detail"
                :loading="loading"
                @edit-project="openProjectEdit"
                @archive="(p: ProjectRow) => onArchive(p, !!p.archivedAt)"
                @remove="onRemoveProject"
                @close="detail = null"
                @add-task="(t: string) => onCreateTask(detail!.id, t)"
                @edit-task="openTaskEdit"
                @remove-task="onRemoveTask"
                @convert-todo="onConvertTodo"
                @convert-schedule="onConvertSchedule"
                @unlink="onUnlink"
              />
            </div>
          </div>
          <n-empty v-if="!loading && !projects.length" description="还没有项目，从右上角新建一个" />
        </n-spin>
      </n-tab-pane>
    </n-tabs>

    <project-task-drawer
      v-model:show="drawerShow"
      :task="drawerTask"
      :project-id="drawerProjectId"
      :tags="tags"
      :create-tag="onCreateTag"
      @save="onTaskSave"
    />

    <n-modal v-model:show="projectModal" preset="card" title="项目" class="proj-modal" :bordered="false">
      <n-form label-placement="top" size="small">
        <n-form-item label="项目名">
          <n-input v-model:value="pform.name" placeholder="例如：工作站移植" />
        </n-form-item>
        <n-form-item label="说明">
          <n-input v-model:value="pform.description" type="textarea" :autosize="{ minRows: 2, maxRows: 5 }" placeholder="这个项目要交付什么" />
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
            <n-color-picker v-model:value="pform.color" :show-alpha="false" :modes="['hex']" />
          </n-form-item>
          <n-form-item label="进度方式">
            <n-select
              v-model:value="pform.progressMode"
              :options="[{ label: '按完成比例', value: 'auto' }, { label: '手动填写', value: 'manual' }]"
            />
          </n-form-item>
        </div>
        <n-form-item v-if="pform.progressMode === 'manual'" label="手动进度（0-100）">
          <n-input-number v-model:value="pform.progressManual" :min="0" :max="100" />
        </n-form-item>
        <div class="proj-form-row">
          <n-form-item label="开始日期">
            <n-date-picker v-model:value="pform.startDate" type="date" clearable />
          </n-form-item>
          <n-form-item label="目标日期">
            <n-date-picker v-model:value="pform.dueDate" type="date" clearable />
          </n-form-item>
        </div>
        <n-form-item label="仓库路径（可选）">
          <n-input v-model:value="pform.repoPath" placeholder="E:\path\to\repo" />
        </n-form-item>
      </n-form>
      <template #footer>
        <div class="proj-modal-foot">
          <n-button size="small" @click="projectModal = false">取消</n-button>
          <n-button size="small" type="primary" :loading="projectSaving" @click="submitProject">保存</n-button>
        </div>
      </template>
    </n-modal>
  </Shell>
</template>
