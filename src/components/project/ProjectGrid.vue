<script setup lang="ts">
import { computed } from 'vue'
import { NButton, NCard, NEmpty, NGrid, NGridItem, NProgress, NSpin, NTag, NText, NDropdown } from 'naive-ui'
import type { DropdownOption } from 'naive-ui'
import type { ProjectRow } from '@/types/api'

/**
 * 项目页的卡片网格：进度环 + 任务统计 + 目标日期 + 优先级/颜色。
 * 页面只保留这一层，点整张卡片打开详情弹窗；排序优先看完成进度（高的在前），
 * 同进度再按状态（进行中 → 规划中 → 暂停 → 已完成），归档项目始终排最后。
 */
const props = defineProps<{
  projects: ProjectRow[]
  loading: boolean
}>()
const emit = defineEmits<{
  (e: 'select', project: ProjectRow): void
  (e: 'edit', project: ProjectRow): void
  (e: 'archive', project: ProjectRow): void
  (e: 'unarchive', project: ProjectRow): void
  (e: 'remove', project: ProjectRow): void
  (e: 'create'): void
}>()

const ordered = computed(() => {
  const rank: Record<string, number> = { 进行中: 0, 规划中: 1, 暂停: 2, 已完成: 3 }
  return props.projects.slice().sort((a, b) => {
    const archived = Number(!!a.archivedAt) - Number(!!b.archivedAt)
    if (archived) return archived
    if (b.progress !== a.progress) return b.progress - a.progress
    const status = (rank[a.status] ?? 9) - (rank[b.status] ?? 9)
    if (status) return status
    return a.sort - b.sort
  })
})

function menu(p: ProjectRow): DropdownOption[] {
  const items: DropdownOption[] = [{ label: '打开详情', key: 'open' }, { label: '编辑项目', key: 'edit' }]
  if (p.archivedAt) items.push({ label: '取消归档', key: 'unarchive' })
  else items.push({ label: '归档', key: 'archive' })
  items.push({ type: 'divider', key: 'd1' })
  items.push({ label: '删除项目', key: 'remove' })
  return items
}

function onMenu(p: ProjectRow, key: string) {
  if (key === 'open') emit('select', p)
  else if (key === 'edit') emit('edit', p)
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
      <span class="hc-muted proj-sort-hint">按完成进度排序</span>
    </div>

    <n-spin :show="loading">
      <n-empty v-if="!projects.length" description="还没有项目，先建一个" />
      <n-grid v-else cols="1 720:2 1180:3" :x-gap="16" :y-gap="16">
        <n-grid-item v-for="p in ordered" :key="p.id">
          <div
            class="proj-card-hit"
            role="button"
            tabindex="0"
            @click="emit('select', p)"
            @keydown.enter="emit('select', p)"
          >
            <n-card size="small" class="proj-card" :class="{ 'is-archived': !!p.archivedAt }">
              <template #header>
                <div class="proj-card-head">
                  <span class="proj-dot" :style="p.color ? { background: p.color } : undefined" />
                  <span class="proj-name">{{ p.name }}</span>
                  <n-tag v-if="p.archivedAt" size="small" :bordered="false">已归档</n-tag>
                </div>
              </template>
              <template #header-extra>
                <div class="proj-card-menu" @click.stop>
                  <n-dropdown trigger="click" :options="menu(p)" @select="(k: string | number) => onMenu(p, String(k))">
                    <n-button text size="small">···</n-button>
                  </n-dropdown>
                </div>
              </template>

              <div class="proj-card-body">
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
          </div>
        </n-grid-item>
      </n-grid>
    </n-spin>
  </div>
</template>
