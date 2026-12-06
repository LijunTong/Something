<script setup lang="ts">
import { computed, ref } from 'vue'
import { NButton, NSwitch, NTag, NEmpty, NSpin, NDropdown, useMessage } from 'naive-ui'
import AppSelect from '@/components/ui/AppSelect.vue'
import type { DropdownOption } from 'naive-ui'
import type { ProjectBoardColumn, ProjectRow, ProjectTagRow, ProjectTaskRow } from '@/types/api'

/**
 * 看板：四列（待办/进行中/已阻塞/已完成），列间拖拽即改状态。
 * Naive UI 没有看板组件，n-table / n-list 都不支持列间拖拽，所以这里只自写列的布局，
 * 卡片、按钮、下拉、开关等控件全部用 Naive UI。
 */
const props = defineProps<{
  columns: ProjectBoardColumn[]
  projects: ProjectRow[]
  loading: boolean
  filterProject: string | null
  onlyOverdue: boolean
  allDone: boolean
  tags: ProjectTagRow[]
  filterTag: string | null
}>()
const emit = defineEmits<{
  (e: 'update:filterProject', v: string | null): void
  (e: 'update:onlyOverdue', v: boolean): void
  (e: 'update:allDone', v: boolean): void
  (e: 'update:filterTag', v: string | null): void
  (e: 'move', task: ProjectTaskRow, status: string): void
  (e: 'edit', task: ProjectTaskRow): void
  (e: 'remove', task: ProjectTaskRow): void
  (e: 'convertTodo', task: ProjectTaskRow): void
  (e: 'convertSchedule', task: ProjectTaskRow): void
  (e: 'unlink', task: ProjectTaskRow, what: 'todo' | 'schedule'): void
}>()
const message = useMessage()

const projectOptions = computed(() => props.projects.map((p) => ({ label: p.name, value: p.id })))
const tagOptions = computed(() => props.tags.map((t) => ({ label: t.name, value: t.id })))
const dragging = ref<string | null>(null)
const overColumn = ref<string | null>(null)

/** 只看逾期：只在前三列起作用，已完成列不筛（已经完成，逾期信息无意义） */
function visibleTasks(tasks: ProjectTaskRow[]): ProjectTaskRow[] {
  if (!props.onlyOverdue) return tasks
  const now = Date.now()
  return tasks.filter((t) => !!t.dueAt && t.dueAt < now && t.status !== '已完成')
}

function overdue(task: ProjectTaskRow): boolean {
  return !!task.dueAt && task.dueAt < Date.now() && task.status !== '已完成'
}

function dueText(ts: number | null): string {
  if (!ts) return ''
  const d = new Date(ts)
  const today = new Date()
  const hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
  if (d.toDateString() === today.toDateString()) return '今天 ' + hm
  return d.getMonth() + 1 + '/' + d.getDate() + ' ' + hm
}

function taskOptions(task: ProjectTaskRow): DropdownOption[] {
  // 已完成的任务不再提供转待办 / 转日程
  const items: DropdownOption[] = [{ label: '编辑', key: 'edit' }]
  // 已转出过的不再重复列灰项，只留下面的「解除关联」，菜单更短、没有点击无反应的项。
  if (task.status !== '已完成') {
    if (!task.hasTodo) items.push({ label: '转为待办', key: 'todo' })
    if (!task.hasSchedule) items.push({ label: '转为日程', key: 'schedule' })
  }
  if (task.hasTodo) items.push({ label: '解除待办关联', key: 'unlinkTodo' })
  if (task.hasSchedule) items.push({ label: '解除日程关联', key: 'unlinkSchedule' })
  items.push({ type: 'divider', key: 'd1' }, { label: '删除任务', key: 'remove' })
  return items
}

function onMenu(task: ProjectTaskRow, key: string) {
  if (key === 'edit') emit('edit', task)
  else if (key === 'todo') emit('convertTodo', task)
  else if (key === 'schedule') emit('convertSchedule', task)
  else if (key === 'unlinkTodo') emit('unlink', task, 'todo')
  else if (key === 'unlinkSchedule') emit('unlink', task, 'schedule')
  else if (key === 'remove') emit('remove', task)
}

function onDragStart(task: ProjectTaskRow, ev: DragEvent) {
  dragging.value = task.id
  if (ev.dataTransfer) {
    ev.dataTransfer.effectAllowed = 'move'
    ev.dataTransfer.setData('text/plain', task.id)
  }
}

function onDrop(status: string, ev: DragEvent) {
  ev.preventDefault()
  overColumn.value = null
  const id = dragging.value || ev.dataTransfer?.getData('text/plain') || ''
  dragging.value = null
  if (!id) return
  const task = props.columns.flatMap((c) => c.tasks).find((t) => t.id === id)
  if (!task || task.status === status) return
  emit('move', task, status)
}

/** 列头计数与列状态同色：待办中性、进行中主色、阻塞警示、完成成功 */
function colTagType(status: string): 'default' | 'info' | 'error' | 'success' {
  if (status === '进行中') return 'info'
  if (status === '已阻塞') return 'error'
  if (status === '已完成') return 'success'
  return 'default'
}
</script>

<template>
  <div class="board-wrap">
    <div class="board-bar ui-toolbar">
      <AppSelect
        :model-value="filterProject"
        :options="projectOptions"
        placeholder="全部项目"
        clearable
        size="sm"
        class="board-filter"
        aria-label="按项目筛选"
        @change="(v: string | number | null) => emit('update:filterProject', v == null ? null : String(v))"
      />
      <AppSelect
        v-if="tagOptions.length"
        :model-value="filterTag"
        :options="tagOptions"
        placeholder="全部标签"
        clearable
        size="sm"
        class="board-filter-tag"
        aria-label="按标签筛选"
        @change="(v: string | number | null) => emit('update:filterTag', v == null ? null : String(v))"
      />
      <label class="board-switch">
        <n-switch :value="onlyOverdue" size="small" @update:value="(v: boolean) => emit('update:onlyOverdue', v)" />只看逾期
      </label>
      <label class="board-switch">
        <n-switch :value="allDone" size="small" @update:value="(v: boolean) => emit('update:allDone', v)" />已完成列显示全部
      </label>
    </div>

    <n-spin :show="loading">
      <div class="board-cols">
        <section
          v-for="col in columns"
          :key="col.status"
          class="board-col"
          :class="{ 'is-over': overColumn === col.status }"
          @dragover.prevent="overColumn = col.status"
          @dragleave="overColumn = overColumn === col.status ? null : overColumn"
          @drop="onDrop(col.status, $event)"
        >
          <header class="board-col-head">
            <span class="board-col-title">{{ col.status }}</span>
            <n-tag size="small" :bordered="false" :type="colTagType(col.status)">{{ visibleTasks(col.tasks).length }}</n-tag>
          </header>
          <n-empty v-if="!visibleTasks(col.tasks).length" size="small" :show-icon="false" description="暂无任务" />
          <article
            v-for="task in visibleTasks(col.tasks)"
            :key="task.id"
            class="board-card"
            :class="{ 'is-dragging': dragging === task.id }"
            draggable="true"
            @dragstart="onDragStart(task, $event)"
            @dragend="dragging = null"
          >
            <div class="board-card-head">
              <strong
                class="board-card-title"
                role="button"
                tabindex="0"
                @click="emit('edit', task)"
                @keydown.enter="emit('edit', task)"
              >{{ task.title }}</strong>
              <n-dropdown trigger="click" :options="taskOptions(task)" @select="(k: string | number) => onMenu(task, String(k))">
                <n-button text size="tiny">···</n-button>
              </n-dropdown>
            </div>
            <div class="board-card-meta">
              <small v-if="task.projectName" class="hc-muted board-card-project">{{ task.projectName }}</small>
              <span v-if="task.dueAt" class="board-due" :class="{ 'is-overdue': overdue(task) }">{{ dueText(task.dueAt) }}</span>
            </div>
            <div v-if="(task.tags && task.tags.length) || task.hasTodo || task.hasSchedule" class="board-card-flags">
              <n-tag
                v-for="tg in task.tags || []"
                :key="tg.id"
                size="tiny"
                round
                :bordered="false"
                :color="{ color: (tg.color || 'var(--primary)') + '22', textColor: tg.color || 'var(--primary)' }"
              >{{ tg.name }}</n-tag>
              <!-- 这两个是「已转出」关联标记，不是任务状态：列标题已经说明状态了 -->
              <n-tag v-if="task.hasTodo" size="tiny" :bordered="false" type="info" title="已转为待办，两处共享同一条记录">已转待办</n-tag>
              <n-tag v-if="task.hasSchedule" size="tiny" :bordered="false" type="success" title="已转为日程，两处共享同一条记录">已转日程</n-tag>
            </div>
          </article>
        </section>
      </div>
    </n-spin>
  </div>
</template>
