<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import HomeCardTitle from '@/components/home/HomeCardTitle.vue'
import { NEmpty, NSpin, NButton, useMessage } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useAutoRows } from '@/composables/useAutoRows'
import type { MailAccount, MailRow } from '@/types/api'

const router = useRouter()
const message = useMessage()
const rows = ref<MailRow[]>([])
const root = ref<HTMLElement | null>(null)
const accounts = ref<MailAccount[]>([])
/** 与邮件页口径一致：只统计已启用的账户（停用账户不该算进「N 个账户」）。 */
const enabledCount = computed(() => accounts.value.filter((a) => a.enabled !== false).length)
const loading = ref(false)

function hhmm(ts: number | null): string {
  if (!ts) return '—'
  const d = new Date(ts)
  const today = new Date()
  const sameDay = d.getFullYear() === today.getFullYear() && d.getMonth() === today.getMonth() && d.getDate() === today.getDate()
  return sameDay
    ? String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
    : (d.getMonth() + 1) + '/' + d.getDate()
}

function accountName(id: string): string {
  const a = accounts.value.find((x) => x.id === id)
  return a ? a.alias || a.email : '本地账户'
}

function initial(m: MailRow): string {
  const s = (m.fromName || m.fromAddr || '邮').trim()
  return s.slice(0, 1).toUpperCase()
}

const visibleRows = useAutoRows(root, { rowPx: 38, chromePx: 54, fallback: 3 })
const list = computed(() => {
  const sorted = [...rows.value].sort((a, b) => Number(b.important) - Number(a.important) || (b.sentAt || 0) - (a.sentAt || 0))
  return sorted.slice(0, visibleRows.value)
})
// 未读口径与邮件页左栏完全一致：只数收件箱（kind = 'inbox'）里本机库里 read = 0 的邮件，
// 既不放草稿箱/垃圾箱的未读，也不看服务器的 FLAGS —— 本地读过的就在这里少一封。
const unread = computed(() => rows.value.length)
const lastSync = computed(() => {
  const t = accounts.value.reduce((s, a) => Math.max(s, a.lastSyncAt || 0), 0)
  return t ? new Date(t).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' }) : '未同步'
})

async function load() {
  if (!hasBridge()) return
  loading.value = true
  try {
    const [list_, accts] = await Promise.all([
      call(() => bridge().mail.list({ unread: true, kind: 'inbox' }), [] as MailRow[]),
      call(() => bridge().mail.accounts(), [] as MailAccount[])
    ])
    rows.value = list_
    accounts.value = accts
  } catch (e) {
    log.exception('home.mail', e)
  } finally {
    loading.value = false
  }
}
/** 同步收件箱：入口在卡片菜单里，直接在卡片所在页拉取，不跳邮件页 */
const syncing = ref(false)
function onMenu(key: string) {
  if (key === 'sync') void syncMail()
}
async function syncMail() {
  if (!accounts.value.length) {
    message.warning('还没有配置邮箱账户，先去设置里添加')
    return
  }
  // 只同步启用的账户：停用的账户留在列表里供查看，但不去连服务器
  const targets = accounts.value.filter((a) => a.enabled !== false)
  if (!targets.length) {
    message.warning('没有启用的邮箱账户，先去设置里启用')
    return
  }
  syncing.value = true
  try {
    let added = 0
    for (const a of targets) {
      const r = await call(() => bridge().mail.sync({ accountId: a.id, limit: 30 }), { ok: true, accountId: a.id, added: 0, updated: 0, total: 0 })
      added += r?.added ?? 0
    }
    message.success('同步完成，新增 ' + added + ' 封')
    await load()
  } catch (e) {
    log.exception('home.mail.sync', e)
    message.error('同步失败：' + ((e as Error).message || '未知错误'))
  } finally {
    syncing.value = false
  }
}

onMounted(load)
const refreshTick = useHomeCardRefresh('mail')
watch(refreshTick, () => { void load() })
</script>

<template>
  <section ref="root" class="sec hc-card-mail">
    <header class="sec-h">
      <HomeCardTitle icon="#i-mail" label="邮件" :count="unread" route="/mail" />
      <div class="sec-actions">
        <HomeCardMenu module="mail" :actions="[{ label: '同步收件箱', key: 'sync' }]" @action="onMenu" />
      </div>
    </header>

    <n-spin :show="loading">
      <n-empty
        :show-icon="false"
        v-if="!accounts.length"
        size="small"
        description="还没有配置邮箱账户，去设置里添加"
      >
        <n-button size="tiny" @click="router.push('/settings?panel=mail')">添加邮箱账户</n-button>
      </n-empty>
      <n-empty :show-icon="false" v-else-if="!list.length" size="small" description="没有未读邮件" />
      <ul v-else class="b-mail">
        <li
          v-for="m in list"
          :key="m.id"
          class="hc-row-link"
          role="button"
          tabindex="0"
          @click="router.push({ path: '/mail', query: { focus: m.id } })"
          @keydown.enter="router.push({ path: '/mail', query: { focus: m.id } })"
        >
          <span class="avatar">{{ initial(m) }}</span>
          <div class="body">
            <h3>{{ m.subject || '（无主题）' }}</h3>
            <p>{{ m.fromName || m.fromAddr || '未知发件人' }} · {{ accountName(m.accountId) }}</p>
          </div>
          <time>{{ hhmm(m.sentAt) }}</time>
        </li>
      </ul>
    </n-spin>

    <div class="b-foot">
      <span>最近同步 <b>{{ lastSync }}</b></span>
      <span>{{ enabledCount ? enabledCount + ' 个账户' : '未配置账户' }}</span>
    </div>
  </section>
</template>
