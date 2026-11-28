<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  NButton, NCard, NEmpty, NInput, NProgress, NSpin, NTag, NText, NDropdown, NDescriptions, NDescriptionsItem,
  useDialog
} from 'naive-ui'
import type { DropdownOption } from 'naive-ui'
import type { ProjectRow, ProjectTaskRow } from '@/types/api'

/**
 * 项目详情面板：项目信息 + 任务列表（每行可转待办 / 转日程 / 解除关联）。
 * 面板宽度只有 320-440px，所以字段用单列 n-descriptions，操作收在标题下的一行工具栏里，
 * 避免标题和一堆按钮抢同一行把项目名挤成省略号。
 */
const props = defineProps<{
  detail: ProjectRow | null
  loading: boolean
}>()
const emit = defineEmits<{
  (e: 'editProject', project: ProjectRow): void
  (e: 'archive', project: ProjectRow): void
  (e: 'remove', project: ProjectRow): void
  (e: 'close'): void
  (e: 'addTask', title: string): void
  (e: 'editTask', task: ProjectTaskRow): void
  (e: 'removeTask', task: ProjectTaskRow): void
  (e: 'convertTodo', task: ProjectTaskRow): void
  (e: 'convertSchedule', task: ProjectTaskRow): void
  (e: 'unlink', task: ProjectTaskRow, what: 'todo' | 'schedule'): void
}>()
const dialog = useDialog()

function tagText(t: ProjectTaskRow): string {
  return (t.tags || []).map((x) => x.name).join(' · ')
}
const quick = ref('')

const tasks = computed<ProjectTaskRow[]>(() => props.detail?.tasks || [])
const groups = computed(() => {
  const order = ['进行中', '待办', '已阻塞', '已完成', '已取消']
  return order
    .map((status) => ({ status, items: tasks.value.filter((t) => t.status === status) }))
    .filter((g) => g.items.length)
})

function addQuick() {
  const title = quick.value.trim()
  if (!title) return
  emit('addTask', title)
  quick.value = ''
}

function dueText(ts: number | null | undefined): string {
  if (!ts) return ''
  const d = new Date(ts)
  return d.getMonth() + 1 + '/' + d.getDate() + ' ' + String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
}

function rowMenu(t: ProjectTaskRow): DropdownOption[] {
  const items: DropdownOption[] = [
    { label: '编辑', key: 'edit' },
    { label: t.hasTodo ? '已转待办' : '转为待办', key: 'todo', disabled: !!t.hasTodo },
    { label: t.hasSchedule ? '已转日程' : '转为日程', key: 'schedule', disabled: !!t.hasSchedule }
  ]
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
  <div class="proj-panel-wrap">
    <n-spin :show="loading">
      <n-empty v-if="!detail" description="从左边选一个项目，或者先新建" />
      <template v-else>
        <n-card size="small" class="proj-panel-head">
          <template #header>
            <div class="proj-panel-title">
              <span class="proj-dot" :style="detail.color ? { background: detail.color } : undefined" />
              <span class="proj-name">{{ detail.name }}</span>
            </div>
          </template>
          <template #header-extra>
            <n-button size="tiny" quaternary @click="emit('close')">收起</n-button>
          </template>

          <div class="proj-panel-toolbar">
            <n-tag size="small" :bordered="false">{{ detail.status }}</n-tag>
            <n-tag size="small" :bordered="false">{{ detail.priority }}优先级</n-tag>
            <n-tag v-if="detail.archivedAt" size="small" :bordered="false" type="warning">已归档</n-tag>
            <span class="proj-panel-actions">
              <n-button size="tiny" @click="emit('editProject', detail)">编辑</n-button>
              <n-button size="tiny" @click="emit('archive', detail)">{{ detail.archivedAt ? '取消归档' : '归档' }}</n-button>
              <n-button size="tiny" type="error" quaternary @click="confirmRemoveProject">删除</n-button>
            </span>
          </div>

          <div class="proj-panel-body">
            <div class="proj-panel-ring">
              <div class="proj-ring">
                <n-progress
                  type="circle"
                  :percentage="detail.progress"
                  :stroke-width="7"
                  :show-indicator="false"
                  :color="detail.color || undefined"
                  class="proj-ring-graph"
                  style="width: 76px; height: 76px"
                />
                <span class="proj-ring-text"><n-text>{{ detail.progress }}%</n-text></span>
              </div>
              <small class="hc-muted">{{ detail.progressMode === 'manual' ? '手动进度' : '按完成比例' }}</small>
            </div>
            <n-descriptions :column="1" label-placement="left" size="small" class="proj-panel-desc">
              <n-descriptions-item label="任务">{{ detail.taskCount }} 条（取消 {{ detail.canceledCount }}）</n-descriptions-item>
              <n-descriptions-item label="进度">已完成 {{ detail.doneCount }} · 进行中 {{ detail.doingCount }} · 阻塞 {{ detail.blockedCount }}</n-descriptions-item>
              <n-descriptions-item label="专注">
                本周 {{ detail.focusWeek || 0 }} · 近 7 天 {{ detail.focusMinutes || 0 }} · 累计 {{ detail.focusTotal || 0 }} 分钟
              </n-descriptions-item>
              <n-descriptions-item v-if="(detail.focusByTask || []).length" label="专注最多">
                <div class="proj-focus-list">
                  <div v-for="f in detail.focusByTask" :key="f.taskId" class="proj-focus-row">
                    <span class="proj-focus-name">{{ f.title }}</span>
                    <n-text depth="3">{{ f.minutes }} 分钟</n-text>
                  </div>
                </div>
              </n-descriptions-item>
              <n-descriptions-item label="目标日期">{{ detail.dueDate || '未设' }}</n-descriptions-item>
              <n-descriptions-item label="仓库路径">{{ detail.repoPath || '未关联' }}</n-descriptions-item>
              <n-descriptions-item label="说明">{{ detail.description || '—' }}</n-descriptions-item>
            </n-descriptions>
          </div>
        </n-card>

        <n-card size="small" class="proj-tasks">
          <template #header><span>任务</span></template>
          <template #header-extra>
            <n-input
              v-model:value="quick"
              size="small"
              placeholder="加一条任务，回车提交"
              class="proj-quick"
              @keydown.enter="addQuick"
            />
          </template>

          <n-empty v-if="!tasks.length" size="small" description="还没有任务" />
          <section v-for="g in groups" :key="g.status" class="proj-task-group">
            <div class="proj-task-group-head">
              <span class="hc-muted">{{ g.status }}</span>
              <n-tag size="small" :bordered="false">{{ g.items.length }}</n-tag>
            </div>
            <div v-for="t in g.items" :key="t.id" class="proj-task-row">
              <span class="proj-task-title" role="button" tabindex="0" @click="emit('editTask', t)" @keydown.enter="emit('editTask', t)">{{ t.title }}</span>
              <span class="proj-task-flags">
                <small v-if="tagText(t)" class="proj-task-tags">{{ tagText(t) }}</small>
                <n-tag v-if="t.hasTodo" size="tiny" :bordered="false" type="info">待办</n-tag>
                <n-tag v-if="t.hasSchedule" size="tiny" :bordered="false" type="success">日程</n-tag>
                <small v-if="t.dueAt" class="hc-muted">{{ dueText(t.dueAt) }}</small>
              </span>
              <span class="proj-task-ops">
                <n-button v-if="!t.hasTodo" size="tiny" quaternary @click="emit('convertTodo', t)">转待办</n-button>
                <n-button v-if="!t.hasSchedule" size="tiny" quaternary @click="emit('convertSchedule', t)">转日程</n-button>
                <n-dropdown trigger="click" :options="rowMenu(t)" @select="(k: string | number) => onRowMenu(t, String(k))">
                  <n-button size="tiny" text>···</n-button>
                </n-dropdown>
              </span>
            </div>
          </section>
        </n-card>
      </template>
    </n-spin>
  </div>
</template>
