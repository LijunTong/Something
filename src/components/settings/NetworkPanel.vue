<script setup lang="ts">
import SectionTitle from '@/components/settings/SectionTitle.vue'
import { computed, onMounted, ref } from 'vue'
import { NCard, NSelect, NInput } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import { useAppStore } from '@/stores/app'

/**
 * 网络面板：只放「连出去走不走代理」，不承载代理客户端本身。
 * 保存后 Rust 侧立刻下发到 net 模块，HTTP（信息流/天气/物流/更新）与
 * 邮件 IMAP/SMTP 的 CONNECT 隧道同时生效，不用重启。
 */
const store = useAppStore()

const proxyMode = ref<'auto' | 'off' | 'custom'>('auto')
const proxyUrl = ref('')
const proxyInfo = ref<{ effective: string; source: string } | null>(null)
const proxyHint = 'http://127.0.0.1:7897'
const PROXY_MODES = [
  { label: '自动（系统代理 / 环境变量）', value: 'auto' },
  { label: '直连（不使用代理）', value: 'off' },
  { label: '自定义代理', value: 'custom' }
]

const proxyEffText = computed(() => {
  if (!proxyInfo.value) return ''
  const p = proxyInfo.value
  if (!p.effective) return '当前直连'
  const label: Record<string, string> = { custom: '自定义', system: '系统代理', env: '环境变量' }
  return '当前生效：' + p.effective + (label[p.source] ? '（' + label[p.source] + '）' : '')
})

async function loadProxy() {
  const n = store.settings?.network
  if (n) {
    proxyMode.value = n.proxyMode
    proxyUrl.value = n.proxy
  }
  if (!hasBridge()) return
  try {
    proxyInfo.value = await call(() => bridge().system.proxy(), null)
  } catch (e) {
    log.exception('settings.network', e)
  }
}

/** 落库后回读一次实际生效的代理，界面显示的永远是真在用的那个 */
async function applyProxy(mode: 'auto' | 'off' | 'custom', url: string) {
  await store.saveSettings({ network: { proxyMode: mode, proxy: url } })
  if (!hasBridge()) return
  try {
    proxyInfo.value = await call(() => bridge().system.proxy(), null)
  } catch (e) {
    log.exception('settings.network', e)
  }
}

function onProxyMode(value: string) {
  proxyMode.value = value as 'auto' | 'off' | 'custom'
  void applyProxy(proxyMode.value, proxyUrl.value)
}

function onProxyUrl() {
  const url = proxyUrl.value.trim()
  if (url && !/^[a-zA-Z][\w+.-]*:\/\//.test(url)) {
    proxyUrl.value = 'http://' + url
  }
  void applyProxy(proxyMode.value, proxyUrl.value.trim())
}

onMounted(() => {
  void loadProxy()
})
</script>

<template>
  <n-card size="small" title="网络">
    <p class="set-muted">这里只决定「连出去时走不走代理」，应用本身不是代理客户端；系统代理由操作系统或 Clash 这类工具提供。</p>

    <SectionTitle title="代理" />
    <div class="set-inline set-inline-between">
      <span>代理方式</span>
      <n-select
        :value="proxyMode"
        :options="PROXY_MODES"
        size="small"
        class="set-proxy-select"
        @update:value="onProxyMode"
      />
    </div>
    <div v-if="proxyMode === 'custom'" class="set-inline set-inline-between">
      <span>代理地址</span>
      <n-input
        v-model:value="proxyUrl"
        size="small"
        class="set-proxy-select"
        :placeholder="proxyHint"
        @blur="onProxyUrl"
      />
    </div>
    <span v-if="proxyEffText" class="set-muted">{{ proxyEffText }}</span>
    <span class="set-muted">
      「自动」先读 Windows 系统代理，没有再看 HTTPS_PROXY / ALL_PROXY 环境变量；自定义支持
      http://user:pass@host:port 的 Basic 认证。
    </span>

    <SectionTitle title="作用范围" />
    <span class="set-muted">
      信息流抓取、天气、物流、更新检查与安装包下载走 HTTP 代理；邮件收信（IMAP）与发信（SMTP）走
      HTTP CONNECT 隧道，TLS 握手压在隧道上。
    </span>
    <span class="set-muted">本机回环地址（127.0.0.1、localhost）始终直连；代理不可用时邮件会回退直连重试一次，其余请求直接报错。</span>
  </n-card>
</template>

<style scoped>
/* 只放布局：下拉/输入框固定的宽度，外观交给 Naive UI 主题 */
.set-proxy-select {
  width: 260px;
}
</style>
