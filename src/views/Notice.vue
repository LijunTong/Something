<script setup lang="ts">
// 通知中心：本机全部通知的统一管理页（事件通知行 + 规则派生提醒）。
// 与首页「今日通知」卡片同一口径：写操作后主进程广播 data:changed(notification)，
// 卡片、侧栏角标与本页一起刷新，不需要各自再定规则。
import { computed, onActivated, onBeforeUnmount, onDeactivated, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  NBadge, NButton, NCard, NEmpty, NPopconfirm,
  NSpin, NTag, NText, NAlert, useMessage
} from 'naive-ui'
import PageHead from '@/components/PageHead.vue'
import AppTabs from '@/components/ui/AppTabs.vue'
import AppSelect from '@/components/ui/AppSelect.vue'
import type { TabItem } from '@/components/ui/types'
import { bridge, call, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useFocusQuery } from '@/composables/useFocusQuery'
import type { NotificationItem, NotifyCounts, NotifyPage } from '@/types/api'
import '@/styles/notice.css'

const router = useRouter()
const message = useMessage()

const MODULE_LABEL: Record<string, string> = {
  schedule: '日程', todo: '待办', pomodoro: '番茄钟', mail: '邮件', weather: '天气', system: '系统',
  project: '项目'
}
const MODULE_ICON: Record<string, string> = {
  schedule: '#i-clock', todo: '#i-check', pomodoro: '#i-timer',
  mail: '#i-mail', weather: '#i-sun', system: '#i-bell', project: '#i-folder'
}
const MODULE_ROUTE: Record<string, string> = {
  schedule: '/schedule', todo: '/todo', pomodoro: '/pomodoro',
  mail: '/mail', weather: '/weather', system: '/settings', project: '/projects'
}

const MODULE_OPTIONS = [
  { label: '全部模块', value: '' },
  { label: '日程', value: 'schedule' },
  { label: '待办', value: 'todo' },
  { label: '番茄钟', value: 'pomodoro' },
  { label: '邮件', value: 'mail' },
  { label: '天气', value: 'weather' },
  { label: '系统', value: 'system' },
  { label: '项目', value: 'project' }
]

const PAGE_SIZE = 60
const items = ref<NotificationItem[]>([])
const counts = ref<NotifyCounts>({ total: 0, unread: 0, byModule: {} })
const loading = ref(false)
const busy = ref('')
const onlyUnread = ref(false)
const moduleFilter = ref('')
const readItems = computed<TabItem[]>(() => [
  { key: 'all', label: '全部', count: counts.value.total },
  { key: 'unread', label: '未读', count: counts.value.unread }
])
const readTab = computed({
  get: () => onlyUnread.value ? 'unread' : 'all',
  set: (v: string) => { onlyUnread.value = v === 'unread' }
})
function onModuleChange(v: string | number | null) {
  moduleFilter.value = v == null ? '' : String(v)
}
const hasMore = ref(false)
let offNotify: (() => void) | null = null
// 深链定位：仪表盘点某条提醒 → /notice?focus=<id>，落地后把该条滚到中间并临时高亮
const {
  focusId: focusKey,
  hint: hint,
  highlight: highlightId,
  locate: locateFocus,
  miss: missFocus,
  dismiss: dismissHint
} = useFocusQuery()

const NOTIFY_SOURCES = '日程 / 待办 / 番茄钟 / 邮件 / 天气'
const subtitle = computed(() =>
  '共 ' + counts.value.total + ' 条 · 未读 ' + counts.value.unread + ' 条 · ' + NOTIFY_SOURCES + '统一在这里'
)

/** 按自然日分组：今天 / 昨天 / 更早，长列表才有时间坐标 */
const groups = computed(() => {
  const startToday = new Date()
  startToday.setHours(0, 0, 0, 0)
  const todayAt = startToday.getTime()
  const yesterdayAt = todayAt - 86400000
  const buckets: Array<{ key: string; label: string; items: NotificationItem[] }> = [
    { key: 'today', label: '今天', items: [] },
    { key: 'yesterday', label: '昨天', items: [] },
    { key: 'earlier', label: '更早', items: [] }
  ]
  items.value.forEach((n) => {
    if (n.at >= todayAt) buckets[0].items.push(n)
    else if (n.at >= yesterdayAt) buckets[1].items.push(n)
    else buckets[2].items.push(n)
  })
  return buckets.filter((b) => b.items.length > 0)
})

function labelOf(moduleName: string): string {
  return MODULE_LABEL[moduleName] || moduleName
}

function iconOf(moduleName: string): string {
  return MODULE_ICON[moduleName] || '#i-bell'
}

function clockText(ts: number): string {
  return new Date(ts).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })
}

function errMsg(e: unknown): string {
  return e instanceof Error ? e.message : String(e)
}

async function loadCounts() {
  const c = await call(() => bridge().notification.counts(), null as unknown as NotifyCounts)
  if (c) counts.value = c
}

async function load(append = false) {
  if (!hasBridge()) return
  if (loading.value) return
  loading.value = true
  try {
    const offset = append ? items.value.length : 0
    const page = await call(
      () => bridge().notification.list({
        module: moduleFilter.value || undefined,
        onlyUnread: onlyUnread.value || undefined,
        limit: PAGE_SIZE,
        offset
      }),
      { items: [], total: 0, offset: 0, limit: PAGE_SIZE, hasMore: false } as NotifyPage
    )
    items.value = append ? items.value.concat(page.items) : page.items
    hasMore.value = page.hasMore
    if (!append) await loadCounts()
  } catch (e) {
    log.exception('notice.list', e)
    message.error('读取通知失败：' + errMsg(e))
  } finally {
    loading.value = false
  }
}

/** 写操作后主进程会广播，这里主动再拉一次，避免广播在浏览器预览里不存在 */
async function afterWrite() {
  await load(false)
}

async function markAll() {
  busy.value = 'all'
  try {
    await call(() => bridge().notification.markAllRead(), 0)
    message.success('已全部标记为已读')
    await afterWrite()
  } catch (e) {
    log.exception('notice.markAll', e)
    message.error('操作失败：' + errMsg(e))
  } finally {
    busy.value = ''
  }
}

async function markOne(item: NotificationItem) {
  try {
    await call(() => bridge().notification.markRead(item.id), false)
    item.read = true
    await loadCounts()
  } catch (e) {
    log.exception('notice.markRead', e)
    message.error('操作失败：' + errMsg(e))
  }
}

async function removeOne(item: NotificationItem) {
  try {
    await call(() => bridge().notification.remove(item.id), false)
    items.value = items.value.filter((n) => n.id !== item.id)
    await loadCounts()
  } catch (e) {
    log.exception('notice.remove', e)
    message.error('删除失败：' + errMsg(e))
  }
}

async function clearRead() {
  busy.value = 'clear'
  try {
    const n = await call(() => bridge().notification.clearRead(), 0)
    message.success('已清除 ' + n + ' 条已读通知')
    await afterWrite()
  } catch (e) {
    log.exception('notice.clearRead', e)
    message.error('清除失败：' + errMsg(e))
  } finally {
    busy.value = ''
  }
}

/** 点模块图标跳到来源页面：通知的落点必须是产生它的地方 */
function openModule(item: NotificationItem) {
  const to = MODULE_ROUTE[item.module]
  if (to) void router.push(to)
}

watch([onlyUnread, moduleFilter], () => { void load(false) })

/** 深链定位：目标可能被「未读 / 模块」筛掉，也可能不在第一页，先回到全部再查一次。 */
async function applyFocus(id: string): Promise<void> {
  const key = String(id || '')
  if (!key) return
  onlyUnread.value = false
  moduleFilter.value = ''
  await load(false)
  let target = items.value.find((i) => i.id === key)
  if (!target) {
    // 超过一页的历史条目：按 id 现查一次并插到列表最前，保证能看见并定位
    const one = await call(() => bridge().notification.get(key), null as NotificationItem | null)
    if (one) {
      items.value = [one].concat(items.value)
      target = one
    }
  }
  if (!target) { missFocus(); return }
  const when = new Date(target.at).toLocaleString('zh-CN', {
    month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit'
  })
  await locateFocus(key, '来自仪表盘：' + target.title + ' · ' + when)
}

onMounted(async () => {
  await load(false)
  await applyFocus(focusKey.value)
})

// 与 Mail / Todo 一样：页面被 KeepAlive 缓存，订阅跟着激活状态挂卸，
// 否则切走后仍在后台反复拉通知列表。
onActivated(() => {
  if (!hasBridge()) return
  offNotify?.()
  offNotify = bridge().onDataChanged((p) => {
    // settings 也算：关掉「通知 › 某模块」后，该模块的历史行与派生条目要立刻从本页消失。
    if (p.domain === 'notification' || p.domain === 'settings') void load(false)
  })
  // 离开期间日程/待办/天气可能已经推了新提醒，回来时先补一次，别等下一次写库才刷新。
  void load(false)
})
onDeactivated(() => {
  if (offNotify) { offNotify(); offNotify = null }
})

// 同一页面里再从仪表盘点另一条时重新定位
watch(focusKey, (v) => { void applyFocus(String(v || '')) })

onBeforeUnmount(() => {
  if (offNotify) { offNotify(); offNotify = null }
})
</script>

<template>
  <PageHead back large class="nt-head">
    <template #crumb><RouterLink to="/">首页</RouterLink><span class="sl">/</span><span>{{ $route.meta.title }}</span></template>
    <template #subtitle>{{ subtitle }}</template>
    <template #actions>
      <n-button size="medium" :disabled="!counts.unread" :loading="busy === 'all'" @click="markAll">全部已读</n-button>
      <n-popconfirm @positive-click="clearRead">
        <template #trigger>
          <n-button size="medium" :loading="busy === 'clear'">清除已读</n-button>
        </template>
        删除所有已读通知？连同已读的提醒类条目一起清空。
      </n-popconfirm>
    </template>

    <n-alert v-if="hint" :type="hint.type" closable :bordered="false" class="focus-hint" @close="dismissHint">
      <div class="focus-hint-row">
        <span>{{ hint.text }}</span>
        <n-button text size="tiny" @click="dismissHint">清除定位</n-button>
      </div>
    </n-alert>

    <section class="nt-page">
      <div class="ui-toolbar nt-toolbar">
        <AppTabs v-model="readTab" variant="pill" :items="readItems" aria-label="通知状态" />
        <AppSelect
          class="nt-module"
          size="sm"
          :model-value="moduleFilter"
          :options="MODULE_OPTIONS"
          aria-label="模块筛选"
          @change="onModuleChange"
        />
        <div class="ui-toolbar-end">
          <span class="nt-count">{{ items.length }} / {{ counts.total }} 条</span>
        </div>
      </div>

      <n-spin :show="loading">
        <n-empty v-if="!items.length" class="nt-empty" description="没有符合条件的通知">
          <template #extra>
            <span class="nt-muted">日程、待办到期、番茄钟结束与邮件都会在这里留下记录</span>
          </template>
        </n-empty>

        <div v-else class="nt-card">
          <div v-for="g in groups" :key="g.key" class="nt-group">
            <div class="nt-group-title">{{ g.label }}</div>
            <div
              v-for="n in g.items"
              :key="n.id"
              class="nt-row"
              :class="{ 'focus-flash': highlightId === n.id }"
              :data-focus-id="n.id"
            >
              <button type="button" class="nt-ico" :title="'打开' + labelOf(n.module)" @click="openModule(n)">
                <n-badge dot :show="!n.read" :offset="[2, 0]">
                  <svg viewBox="0 0 24 24"><use :href="iconOf(n.module)" /></svg>
                </n-badge>
              </button>
              <div class="nt-main">
                <span class="nt-title">
                  <n-text v-if="!n.read" strong>{{ n.title }}</n-text>
                  <span v-else>{{ n.title }}</span>
                  <n-tag v-if="n.level === 'strong'" size="tiny" type="warning">强提醒</n-tag>
                  <n-tag v-if="n.derived" size="tiny">规则</n-tag>
                </span>
                <span class="nt-body">{{ n.body || labelOf(n.module) }}</span>
              </div>
              <div class="nt-side">
                <n-tag size="tiny" :bordered="false">{{ labelOf(n.module) }}</n-tag>
                <span class="nt-time">{{ clockText(n.at) }}</span>
                <div class="nt-actions">
                  <n-button v-if="!n.read" size="tiny" quaternary @click="markOne(n)">标为已读</n-button>
                  <n-popconfirm v-if="!n.derived" @positive-click="removeOne(n)">
                    <template #trigger><n-button size="tiny" quaternary type="error">删除</n-button></template>
                    删除这条通知？不影响产生它的数据。
                  </n-popconfirm>
                </div>
              </div>
            </div>
          </div>

          <div v-if="hasMore" class="nt-more">
            <n-button size="small" :loading="loading" @click="load(true)">加载更多</n-button>
          </div>
        </div>
      </n-spin>
    </section>
  </PageHead>
</template>


