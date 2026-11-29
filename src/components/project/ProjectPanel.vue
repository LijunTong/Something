<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  NButton, NCard, NCheckbox, NDescriptions, NDescriptionsItem, NDivider, NDropdown, NEmpty, NInput, NModal,
  NProgress, NSpin, NTag, NText, NTimeline, NTimelineItem, useDialog, useThemeVars
} from 'naive-ui'
import type { DropdownOption } from 'naive-ui'
import type { ProjectRow, ProjectTaskRow } from '@/types/api'

/**
 * 项目详情弹窗：项目进度/统计 + 任务列表。
 * 页面只保留卡片网格，点卡片打开这里；任务行默认只露勾选、标题和「···」，
 * 转待办 / 转日程 / 解除关联全部收进「···」菜单，避免一行堆四五个按钮。
 * 快速添加走标题输入框回车，详细添加打开项目任务抽屉（ProjectTaskDrawer）。
 */
const props = defineProps<{
  show: boolean
  detail: ProjectRow | null
  loading: boolean
  addingQuick?: boolean
}>()
const emit = defineEmits<{
  (e: 'update:show', v: boolean): void
  (e: 'editProject', project: ProjectRow): void
  (e: 'archive', project: ProjectRow): void
  (e: 'remove', project: ProjectRow): void
  (e: 'addTask', title: string): void
  (e: 'addTaskDetailed'): void
  (e: 'editTask', task: ProjectTaskRow): void
  (e: 'removeTask', task: ProjectTaskRow): void
  (e: 'toggleTask', task: ProjectTaskRow, done: boolean): void
  (e: 'convertTodo', task: ProjectTaskRow): void
  (e: 'convertSchedule', task: ProjectTaskRow): void
  (e: 'unlink', task: ProjectTaskRow, what: 'todo' | 'schedule'): void
}>()
const dialog = useDialog()
const themeVars = useThemeVars()
const quick = ref('')

const tasks = computed<ProjectTaskRow[]>(() => props.detail?.tasks || [])
/**
 * 时间轴排序：未完成在前（进行中 → 待办 → 已阻塞，同组按截止早的在前），
 * 已完成按完成时间正序接在后面；已取消不进入时间轴，只在统计里计数。
 */
const OPEN_RANK: Record<string, number> = { '进行中': 0, '待办': 1, '已阻塞': 2 }
const timeline = computed<ProjectTaskRow[]>(() => {
  const open = tasks.value
    .filter((t) => t.status !== '已完成' && t.status !== '已取消')
    .sort((a, b) => (OPEN_RANK[a.status] ?? 3) - (OPEN_RANK[b.status] ?? 3) || (a.dueAt ?? Infinity) - (b.dueAt ?? Infinity))
  const done = tasks.value
    .filter((t) => t.status === '已完成')
    .sort((a, b) => (a.completedAt ?? 0) - (b.completedAt ?? 0))
  return [...open, ...done]
})

/** 时间轴节点颜色复用 Naive 的语义色：完成=success、阻塞=error、进行中=info */
function timelineType(t: ProjectTaskRow): 'default' | 'info' | 'success' | 'error' {
  if (t.status === '已完成') return 'success'
  if (t.status === '已阻塞') return 'error'
  if (t.status === '进行中') return 'info'
  return 'default'
}

function tagText(t: ProjectTaskRow): string {
  return (t.tags || []).map((x) => x.name).join(' · ')
}

function priorityType(p: string): 'default' | 'info' | 'warning' | 'error' | 'success' {
  if (p === '高') return 'error'
  if (p === '中') return 'warning'
  if (p === '低') return 'info'
  return 'default'
}

function addQuick() {
  const title = quick.value.trim()
  if (!title) return
  emit('addTask', title)
  quick.value = ''
}

function overdue(t: ProjectTaskRow): boolean {
  return !!t.dueAt && t.dueAt < Date.now() && t.status !== '已完成' && t.status !== '已取消'
}

/** 任务行只展示一个时间：已完成的给完成时间，其余给截止时间 */
function timeText(t: ProjectTaskRow): string {
  if (t.status === '已完成' && t.completedAt) return '完成 ' + stamp(t.completedAt)
  if (t.dueAt) return stamp(t.dueAt)
  return ''
}

function stamp(ts: number): string {
  const d = new Date(ts)
  const now = new Date()
  const hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
  if (d.toDateString() === now.toDateString()) return '今天 ' + hm
  const tomorrow = new Date(now.getTime() + 86_400_000)
  if (d.toDateString() === tomorrow.toDateString()) return '明天 ' + hm
  return d.getMonth() + 1 + '/' + d.getDate() + ' ' + hm
}

/** 快速添加继承项目目标日期：提示里写明，避免加完才发现没截止 */
const quickDue = computed(() => {
  const due = props.detail?.dueDate
  return due ? '截止 ' + due.slice(5).replace(/-/g, '/') : ''
})

function rowMenu(t: ProjectTaskRow): DropdownOption[] {
  // 已完成的任务状态已闭环，不再提供转待办 / 转日程
  const items: DropdownOption[] = [{ label: '编辑', key: 'edit' }]
  if (t.status !== '已完成') {
    items.push(
      { label: t.hasTodo ? '已转待办' : '转为待办', key: 'todo', disabled: !!t.hasTodo },
      { label: t.hasSchedule ? '已转日程' : '转为日程', key: 'schedule', disabled: !!t.hasSchedule }
    )
  }
  if (t.hasTodo) items.push({ label: '解除待办关联', key: 'unlinkTodo' })
  if (t.hasSchedule) items.push({ label: '解除日程关联', key: 'unlinkSchedule' })
  items.push({ type: 'divider', key: 'd1' }, { label: '删除任务', key: 'remove' })
  return items
}

function onRowMenu(t: ProjectTaskRow, key: string) {
  if (key === 'edit') emit('editTask', t)
  else if (key === 'todo') emit('convertTodo', t)
  else if (key === 'schedule') emit('convertSchedule', t)
  else if (key === 'unlinkTodo') emit('unlink', t, 'todo')
  else if (key === 'unlinkSchedule') emit('unlink', t, 'schedule')
  else if (key === 'remove') confirmRemove(t)
}

function confirmRemove(t: ProjectTaskRow) {
  dialog.warning({
    title: '删除任务',
    content: '「' + t.title + '」会被删除；已转换出的待办与日程不会跟着删。',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: () => emit('removeTask', t)
  })
}

function confirmRemoveProject() {
  if (!props.detail) return
  const p = props.detail
  dialog.warning({
    title: '删除项目',
    content: '「' + p.name + '」及其 ' + p.taskCount + ' 条项目任务会被删除；已转换成待办的任务会保留，只解除关联。',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: () => emit('remove', p)
  })
}
</script>

<template>
  <n-modal
    :show="show"
    :mask-closable="true"
    @update:show="(v: boolean) => emit('update:show', v)"
  >
    <n-card
      class="proj-detail-card"
      :bordered="false"
      closable
      @close="emit('update:show', false)"
    >
      <template #header>
        <div v-if="detail" class="proj-detail-head">
          <span class="proj-dot" :style="detail.color ? { background: detail.color } : undefined" />
          <span class="proj-name">{{ detail.name }}</span>
          <n-tag size="small" :bordered="false">{{ detail.status }}</n-tag>
          <n-tag size="small" :bordered="false" :type="priorityType(detail.priority)">{{ detail.priority }}优先级</n-tag>
          <n-tag v-if="detail.archivedAt" size="small" :bordered="false" type="warning">已归档</n-tag>
        </div>
        <div v-else class="proj-detail-head">项目详情</div>
      </template>

      <template #header-extra>
        <div v-if="detail" class="proj-detail-actions">
          <n-button size="tiny" @click="emit('editProject', detail)">编辑</n-button>
          <n-button size="tiny" @click="emit('archive', detail)">{{ detail.archivedAt ? '取消归档' : '归档' }}</n-button>
          <n-button size="tiny" type="error" quaternary @click="confirmRemoveProject">删除</n-button>
        </div>
      </template>

      <n-spin :show="loading">
        <n-empty v-if="!detail" description="项目不存在或已被删除" />
        <div v-else class="proj-detail-body">
          <div class="proj-detail-top">
            <div class="proj-detail-ring">
              <div class="proj-ring">
                <n-progress
                  type="circle"
                  :percentage="detail.progress"
                  :stroke-width="7"
                  :show-indicator="false"
                  :color="detail.color || themeVars.primaryColor"
                  class="proj-ring-graph"
                  style="width: 76px; height: 76px"
                />
                <span class="proj-ring-text"><n-text>{{ detail.progress }}%</n-text></span>
              </div>
              <small class="hc-muted">{{ detail.progressMode === 'manual' ? '手动进度' : '按完成比例' }}</small>
            </div>

            <n-descriptions :column="2" label-placement="left" size="small" class="proj-detail-desc">
              <n-descriptions-item label="任务">{{ detail.taskCount }} 条<template v-if="detail.canceledCount">（取消 {{ detail.canceledCount }}）</template></n-descriptions-item>
              <n-descriptions-item label="进度">
                已完成 {{ detail.doneCount }} · 进行中 {{ detail.doingCount }} · 阻塞 {{ detail.blockedCount }}
              </n-descriptions-item>
              <n-descriptions-item label="目标日期">{{ detail.dueDate || '未设' }}</n-descriptions-item>
              <n-descriptions-item label="开始日期">{{ detail.startDate || '未设' }}</n-descriptions-item>
              <n-descriptions-item label="说明" :span="2">{{ detail.description || '—' }}</n-descriptions-item>
            </n-descriptions>
          </div>

          <n-divider />

          <section class="proj-detail-tasks">
            <div class="proj-tasks-head">
              <span class="proj-tasks-title">任务</span>
              <div class="proj-tasks-add">
                <n-input
                  v-model:value="quick"
                  size="small"
                  :disabled="addingQuick"
                  :placeholder="quickDue ? '新任务（' + quickDue + '）' : '新任务，回车提交'"
                  class="proj-quick-input"
                  @keydown.enter="addQuick"
                />
                <n-button size="small" @click="emit('addTaskDetailed')">详细添加</n-button>
              </div>
            </div>

            <n-empty v-if="!timeline.length" size="small" description="还没有任务，先加一条" />

            <!-- 竖型时间轴：待办与已完成合并成一条时间线，未完成在上、完成按时间接在后面 -->
            <n-timeline v-else class="proj-timeline">
              <n-timeline-item
                v-for="t in timeline"
                :key="t.id"
                :type="timelineType(t)"
              >
                <!-- 时间轴节点直接用任务选择框：已完成显示对勾，点击即切换状态 -->
                <template #icon>
                  <n-checkbox
                    :checked="t.status === '已完成'"
                    @update:checked="(v: boolean) => emit('toggleTask', t, v)"
                  />
                </template>
                <div class="proj-task-row" :class="{ 'is-done': t.status === '已完成' }">
                  <div class="proj-task-main">
                    <span
                      class="proj-task-title"
                      role="button"
                      tabindex="0"
                      @click="emit('editTask', t)"
                      @keydown.enter="emit('editTask', t)"
                    >{{ t.title }}</span>
                    <div class="proj-task-meta">
                      <n-tag v-if="t.status === '进行中'" size="tiny" :bordered="false" type="info">进行中</n-tag>
                      <n-tag v-if="t.status === '已阻塞'" size="tiny" :bordered="false" type="error">已阻塞</n-tag>
                      <n-tag v-if="t.priority === '高'" size="tiny" :bordered="false" type="error">高</n-tag>
                      <n-tag v-if="t.hasTodo" size="tiny" :bordered="false" type="info">待办</n-tag>
                      <n-tag v-if="t.hasSchedule" size="tiny" :bordered="false" type="success">日程</n-tag>
                      <small v-if="tagText(t)" class="proj-task-tags">{{ tagText(t) }}</small>
                      <small v-if="t.status === '已阻塞' && t.blockedReason" class="hc-muted">阻塞：{{ t.blockedReason }}</small>
                    </div>
                  </div>
                  <div class="proj-task-ops">
                    <!-- 逾期借 n-text 的 error 态取色，不在样式里写死颜色 -->
                    <n-text
                      v-if="timeText(t)"
                      class="proj-task-time"
                      :type="overdue(t) ? 'error' : 'default'"
                      depth="3"
                    >{{ timeText(t) }}</n-text>
                    <n-dropdown
                      trigger="click"
                      :options="rowMenu(t)"
                      @select="(k: string | number) => onRowMenu(t, String(k))"
                    >
                      <n-button size="tiny" quaternary circle title="任务操作">
                        <svg class="proj-ico" aria-hidden="true"><use href="#i-more" /></svg>
                      </n-button>
                    </n-dropdown>
                  </div>
                </div>
              </n-timeline-item>
            </n-timeline>
          </section>
        </div>
      </n-spin>
    </n-card>
  </n-modal>
</template>
