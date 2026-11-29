<script setup lang="ts">
import { computed } from 'vue'
import { NButton, NCard, NDropdown, NEllipsis, NEmpty, NGrid, NGridItem, NProgress, NSpin, NTag, NText, useThemeVars } from 'naive-ui'
import type { DropdownOption } from 'naive-ui'
import type { ProjectRow } from '@/types/api'

/**
 * 项目页的卡片网格：左侧进度环 + 右侧任务/进度/专注/起止/说明，
 * 视觉与详情弹窗同一套信息顺序，卡片里不放仓库路径，点整张卡打开详情弹窗。
 * 排序优先看完成进度（高的在前），同进度再按状态，归档项目始终排最后。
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
/** 未设项目色的卡片跟主题强调色走，避免掉回组件默认蓝 */
const themeVars = useThemeVars()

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

/** 后端存的是本地日期字符串（YYYY-MM-DD），只做展示格式化 */
function dateText(date: string | null): string {
  return date ? date.replace(/-/g, '/') : '未设'
}

function rangeText(p: ProjectRow): string {
  if (!p.startDate && !p.dueDate) return '未设'
  return dateText(p.startDate) + ' – ' + dateText(p.dueDate)
}

/** 过了目标日期且还没完成，卡片上把日期标成提醒色（颜色由主题给） */
function isOverdue(p: ProjectRow): boolean {
  if (!p.dueDate || p.archivedAt || p.status === '已完成') return false
  const now = new Date()
  const today = now.getFullYear() + '-' + String(now.getMonth() + 1).padStart(2, '0') + '-' + String(now.getDate()).padStart(2, '0')
  return p.dueDate < today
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
            <n-card size="small" hoverable class="proj-card" :class="{ 'is-archived': !!p.archivedAt }">
              <template #header>
                <div class="proj-card-head">
                  <span class="proj-dot" :style="p.color ? { background: p.color } : undefined" />
                  <n-button text strong class="proj-name" @click.stop="emit('select', p)">
                    <n-ellipsis :line-clamp="1" :tooltip="false">{{ p.name }}</n-ellipsis>
                  </n-button>
                </div>
              </template>
              <template #header-extra>
                <div class="proj-card-menu" @click.stop>
                  <n-dropdown trigger="click" :options="menu(p)" @select="(k: string | number) => onMenu(p, String(k))">
                    <n-button text size="small">···</n-button>
                  </n-dropdown>
                </div>
              </template>

              <div class="proj-card-tags">
                <n-tag size="small" :bordered="false">{{ p.status }}</n-tag>
                <n-tag size="small" :bordered="false" :type="priorityType(p.priority)">{{ p.priority }}优先级</n-tag>
                <n-tag v-if="p.archivedAt" size="small" :bordered="false">已归档</n-tag>
                <n-tag v-if="p.overdueCount" size="small" :bordered="false" type="error">逾期 {{ p.overdueCount }}</n-tag>
              </div>

              <div class="proj-card-body">
                <div class="proj-ring">
                  <n-progress
                    type="circle"
                    :percentage="p.progress"
                    :stroke-width="7"
                    :show-indicator="false"
                    :color="p.color || themeVars.primaryColor"
                    class="proj-ring-graph"
                    style="width: 84px; height: 84px"
                  />
                  <span class="proj-ring-text"><n-text>{{ p.progress }}%</n-text></span>
                  <small class="hc-muted">{{ p.progressMode === 'manual' ? '手动进度' : '按完成比例' }}</small>
                </div>

                <dl class="proj-facts">
                  <div class="proj-fact">
                    <dt>任务</dt>
                    <dd>{{ p.taskCount }} 条<template v-if="p.canceledCount">（取消 {{ p.canceledCount }}）</template></dd>
                  </div>
                  <div class="proj-fact">
                    <dt>进度</dt>
                    <dd>已完成 {{ p.doneCount }} · 进行中 {{ p.doingCount }} · 阻塞 {{ p.blockedCount }}</dd>
                  </div>
                  <div class="proj-fact">
                    <dt>专注</dt>
                    <dd>本周 {{ p.focusWeek || 0 }} · 近 7 天 {{ p.focusMinutes || 0 }} · 累计 {{ p.focusTotal || 0 }} 分钟</dd>
                  </div>
                  <div class="proj-fact">
                    <dt>起止</dt>
                    <dd>
                      <n-text :type="isOverdue(p) ? 'error' : 'default'" :depth="isOverdue(p) ? 1 : 2">{{ rangeText(p) }}</n-text>
                    </dd>
                  </div>
                  <div class="proj-fact">
                    <dt>说明</dt>
                    <dd>
                      <n-ellipsis v-if="p.description" :line-clamp="2" :tooltip="false" class="proj-fact-desc">
                        {{ p.description }}
                      </n-ellipsis>
                      <n-text v-else depth="3">—</n-text>
                    </dd>
                  </div>
                </dl>
              </div>
            </n-card>
          </div>
        </n-grid-item>
      </n-grid>
    </n-spin>
  </div>
</template>
