<script setup lang="ts">
import { computed } from 'vue'
import { NButton, NCard, NEmpty, NGrid, NGridItem, NProgress, NSpin, NTag, NText, NDropdown } from 'naive-ui'
import type { DropdownOption } from 'naive-ui'
import type { ProjectRow } from '@/types/api'

/**
 * 项目页的卡片网格：进度环 + 任务统计 + 目标日期 + 优先级/颜色。
 * 布局用 n-grid 自动填充，卡片本身用 n-card，外观全部走主题变量。
 */
const props = withDefaults(
  defineProps<{
    projects: ProjectRow[]
    loading: boolean
    /** 分栏打开详情时可用宽度变窄，父组件传 1，避免卡片被压到 200px 以下 */
    columns?: number
  }>(),
  { columns: 3 }
)
const emit = defineEmits<{
  (e: 'select', project: ProjectRow): void
  (e: 'edit', project: ProjectRow): void
  (e: 'archive', project: ProjectRow): void
  (e: 'unarchive', project: ProjectRow): void
  (e: 'remove', project: ProjectRow): void
  (e: 'create'): void
}>()

/** 按状态排序：进行中 → 规划中 → 暂停 → 已完成，同组内按 sort 由后端给出 */
const ordered = computed(() => {
  const rank: Record<string, number> = { 进行中: 0, 规划中: 1, 暂停: 2, 已完成: 3 }
  return props.projects.slice().sort((a, b) => (rank[a.status] ?? 9) - (rank[b.status] ?? 9))
})

function menu(p: ProjectRow): DropdownOption[] {
  const items: DropdownOption[] = [{ label: '编辑项目', key: 'edit' }]
  if (p.archivedAt) items.push({ label: '取消归档', key: 'unarchive' })
  else items.push({ label: '归档', key: 'archive' })
  items.push({ type: 'divider', key: 'd1' })
  items.push({ label: '删除项目', key: 'remove' })
  return items
}

function onMenu(p: ProjectRow, key: string) {
  if (key === 'edit') emit('edit', p)
  else if (key === 'archive') emit('archive', p)
  else if (key === 'unarchive') emit('unarchive', p)
  else if (key === 'remove') emit('remove', p)
}

/** 目标日期在后端是本地日期字符串（YYYY-MM-DD），这里只做展示格式化 */
function dueText(date: string | null): string {
  if (!date) return '未设目标日期'
  return date.replace(/-/g, '/')
}

function priorityType(p: string): 'default' | 'info' | 'warning' | 'error' | 'success' {
  if (p === '高') return 'error'
  if (p === '中') return 'warning'
  if (p === '低') return 'info'
  return 'default'
}
</script>

<template>
  <div class="proj-grid-wrap">
    <div class="proj-grid-bar">
      <span class="hc-muted">共 {{ projects.length }} 个项目</span>
    </div>

    <n-spin :show="loading">
      <n-empty v-if="!projects.length" description="还没有项目，先建一个" />
      <n-grid v-else :cols="props.columns" :x-gap="16" :y-gap="16">
        <n-grid-item v-for="p in ordered" :key="p.id">
          <n-card size="small" class="proj-card" :class="{ 'is-archived': !!p.archivedAt }">
            <template #header>
              <div class="proj-card-head">
                <span class="proj-dot" :style="p.color ? { background: p.color } : undefined" />
                <span class="proj-name">{{ p.name }}</span>
                <n-tag v-if="p.archivedAt" size="small" :bordered="false">已归档</n-tag>
              </div>
            </template>
            <template #header-extra>
              <n-dropdown trigger="click" :options="menu(p)" @select="(k: string | number) => onMenu(p, String(k))">
                <n-button text size="small">···</n-button>
              </n-dropdown>
            </template>

            <div class="proj-card-body" role="button" tabindex="0" @click="emit('select', p)" @keydown.enter="emit('select', p)">
              <div class="proj-ring">
                <n-progress
                  type="circle"
                  :percentage="p.progress"
                  :stroke-width="7"
                  :show-indicator="false"
                  :color="p.color || undefined"
                  class="proj-ring-graph"
                  style="width: 76px; height: 76px"
                />
                <span class="proj-ring-text"><n-text>{{ p.progress }}%</n-text></span>
              </div>
              <div class="proj-meta">
                <div class="proj-tags">
                  <n-tag size="small" :bordered="false">{{ p.status }}</n-tag>
                  <n-tag size="small" :bordered="false" :type="priorityType(p.priority)">{{ p.priority }}优先级</n-tag>
                </div>
                <small class="hc-muted">进行中 {{ p.doingCount }} · 待办 {{ p.todoCount }} · 阻塞 {{ p.blockedCount }}</small>
                <small class="hc-muted">已完成 {{ p.doneCount }}/{{ p.taskCount - p.canceledCount }}（取消 {{ p.canceledCount }}）</small>
                <small class="hc-muted">目标 {{ dueText(p.dueDate) }}</small>
              </div>
            </div>
          </n-card>
        </n-grid-item>
      </n-grid>
    </n-spin>
  </div>
</template>
