<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { NButton, NEmpty, NDrawer, NDrawerContent, useMessage } from 'naive-ui'
import PageHead from '@/components/PageHead.vue'
import { bridge, hasBridge } from '@/lib/ipc'
import { cardView } from '@/composables/useCardViews'
import { CARD_META, CARD_KEYS, useHomeCards, type CardKey } from '@/composables/useHomeCards'
import { triggerHomeRefresh } from '@/composables/useHomeRefresh'
import CardSettingsPanel from '@/components/home/CardSettingsPanel.vue'
import '@/styles/home.css'
import '@/styles/cards.css'

const message = useMessage()
const { shown, hiddenCount } = useHomeCards()
const showCards = ref(false)

/**
 * 首页固定布局：卡片按下面的顺序落到固定槽位，不再支持拖动/缩放。
 * 只保留「卡片设置」里的显隐，隐藏后槽位自动收紧。
 */
const HOME_ORDER: CardKey[] = ['schedule', 'todo', 'weather', 'pomodoro', 'project', 'feed', 'mail', 'notice']
const visibleKeys = computed(() => HOME_ORDER.filter((key) => shown(key)))
const anyCard = computed(() => visibleKeys.value.length > 0)

const WEEKS = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六']
const now = ref(new Date())
const updatedAt = ref('')
let clock: ReturnType<typeof setInterval> | null = null
let unsubscribe: (() => void) | null = null

const dateText = computed(() => {
  const d = now.value
  return d.getFullYear() + ' 年 ' + (d.getMonth() + 1) + ' 月 ' + d.getDate() + ' 日 ' + WEEKS[d.getDay()]
})
const timeText = computed(() => {
  const d = now.value
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0')
})

let refreshPending = false
function refresh() {
  updatedAt.value = timeText.value
  if (refreshPending) return
  refreshPending = true
  requestAnimationFrame(() => {
    refreshPending = false
    if (document.hidden) return
    triggerHomeRefresh()
  })
}

function manualRefresh() {
  refresh()
  message.success('已刷新')
}

const DOMAIN_CARD: Record<string, CardKey | undefined> = {
  todo: 'todo',
  schedule: 'schedule',
  pomodoro: 'pomodoro',
  feed: 'feed',
  mail: 'mail',
  notification: 'notice',
  weather: 'weather'
}

function refreshCard(domain: string) {
  updatedAt.value = timeText.value
  const card = DOMAIN_CARD[domain]
  if (!card) return
  triggerHomeRefresh(card)
}

onMounted(() => {
  updatedAt.value = timeText.value
  clock = setInterval(() => { now.value = new Date() }, 30000)
  if (hasBridge()) {
    unsubscribe = bridge().onDataChanged((p) => {
      if (!p || p.domain === 'settings') return
      refreshCard(p.domain)
    })
  }
})
onBeforeUnmount(() => {
  if (clock) clearInterval(clock)
  if (unsubscribe) { unsubscribe(); unsubscribe = null }
})
</script>

<template>
  <PageHead large>
    <template #subtitle>{{ dateText }} · 数据更新于 {{ updatedAt || timeText }}（本地缓存）</template>
    <template #actions>
      <span class="hc-status"><i class="hc-dot is-ok" />本地数据</span>
      <span v-if="hiddenCount" class="hc-status"><i class="hc-dot is-warn" />{{ hiddenCount }} 张卡片已隐藏</span>
      <n-button size="medium" @click="showCards = true">卡片设置</n-button>
      <n-button size="medium" @click="manualRefresh">刷新</n-button>
    </template>

    <div v-if="anyCard" class="home-bento">
      <div
        v-for="key in visibleKeys"
        :key="key"
        :class="['bento-cell', 'bento-' + key]"
      >
        <component :is="cardView(key)" />
      </div>
    </div>
    <div v-else class="card">
      <n-empty description="首页卡片都被隐藏了">
        <n-button size="small" @click="showCards = true">打开卡片设置</n-button>
      </n-empty>
    </div>

    <n-drawer v-model:show="showCards" :width="420" placement="right">
      <n-drawer-content title="卡片设置" closable :native-scrollbar="false">
        <CardSettingsPanel />
      </n-drawer-content>
    </n-drawer>
  </PageHead>
</template>


