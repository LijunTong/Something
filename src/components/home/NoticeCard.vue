<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import HomeCardTitle from '@/components/home/HomeCardTitle.vue'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { NEmpty, NSpin, useMessage } from 'naive-ui'
import { useRouter } from 'vue-router'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useAutoRows } from '@/composables/useAutoRows'
import type { NotificationItem } from '@/types/api'

const message = useMessage()
const router = useRouter()
const items = ref<NotificationItem[]>([])
const loading = ref(false)
const root = ref<HTMLElement | null>(null)
const marking = ref(false)

const ICONS: Record<string, string> = {
  schedule: '#i-clock', todo: '#i-check', mail: '#i-mail', weather: '#i-sun'
}

/** 接口返回非数组时（旧库/旧后端形状）不能让 computed 抛错：否则每次渲染都会抛一次 */
function asRows(v: unknown): NotificationItem[] {
  return Array.isArray(v) ? (v as NotificationItem[]) : []
}
const visibleRows = useAutoRows(root, { rowPx: 38, chromePx: 54, fallback: 5 })
/** 卡片只列未读：读过的留在通知页里，首页/挂件不再占位。 */
const unreadItems = computed(() => asRows(items.value).filter((i) => !i.read))
const list = computed(() => unreadItems.value.slice(0, visibleRows.value))
const unread = computed(() => unreadItems.value.length)

function onMenu(key: string) {
  if (key === 'readAll') void markAll()
}
function idOf(moduleName: string): string {
  return ICONS[moduleName] || '#i-bell'
}
function timeText(ts: number): string {
  return new Date(ts).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })
}

async function load() {
  if (!hasBridge()) return
  loading.value = true
  try {
    items.value = asRows(await call(() => bridge().notification.today(), [] as NotificationItem[]))
  } catch (e) {
    log.exception('home.notice', e)
  } finally {
    loading.value = false
  }
}

async function markAll() {
  marking.value = true
  try {
    await call(() => bridge().notification.markAllRead(), 0)
    message.success('今日提醒已全部标记为已读')
    await load()
  } catch (e) {
    log.exception('home.notice.read', e)
    message.error('操作失败：' + ((e as Error).message || '未知错误'))
  } finally {
    marking.value = false
  }
}

/** 主进程推送新通知后（系统通知与应用内同一事件源）刷新卡片 */
let offNotify: (() => void) | null = null
onMounted(() => {
  void load()
  if (!hasBridge()) return
  offNotify = bridge().onDataChanged((p) => { if (p.domain === 'notification') void load() })
})
onBeforeUnmount(() => {
  if (offNotify) { offNotify(); offNotify = null }
})
const refreshTick = useHomeCardRefresh('notice')
watch(refreshTick, () => { void load() })
function dotClass(moduleName: string): string {
  if (moduleName === 'mail') return 'blue'
  if (moduleName === 'todo' || moduleName === 'schedule') return 'green'
  return ''
}
</script>

<template>
  <section ref="root" class="sec hc-card-notice">
    <header class="sec-h">
      <HomeCardTitle icon="#i-bell" label="通知" :count="unread" route="/notice" />
      <div class="sec-actions">
        <HomeCardMenu module="notice" :actions="[{ label: '全部已读', key: 'readAll' }]" @action="onMenu" />
      </div>
    </header>

    <n-spin :show="loading">
      <n-empty :show-icon="false" v-if="!list.length" size="small" description="暂无未读提醒" />
      <ul v-else class="b-notice">
        <li
          v-for="n in list"
          :key="n.id"
          class="hc-row-link"
          role="button"
          tabindex="0"
          @click="router.push({ path: '/notice', query: { focus: n.id } })"
          @keydown.enter="router.push({ path: '/notice', query: { focus: n.id } })"
        >
          <i class="nd" :class="dotClass(n.module)" />
          <div class="body">
            <h3>{{ n.title }}</h3>
            <p>{{ n.body || n.module }}</p>
          </div>
          <time>{{ timeText(n.at) }}</time>
        </li>
      </ul>
    </n-spin>

    <div class="b-foot">
      <span>今天 <b>{{ unread }}</b> 条未读</span>
      <span>共 {{ items.length }} 条</span>
    </div>
  </section>
</template>

