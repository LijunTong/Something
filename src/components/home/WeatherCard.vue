<script setup lang="ts">
import { useHomeCardRefresh } from '@/composables/useHomeRefresh'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import HomeCardMenu from '@/components/home/HomeCardMenu.vue'
import { NCard, NSpin, NEmpty, NButton } from 'naive-ui'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { WeatherCity, WeatherData } from '@/types/api'

const router = useRouter()
const cities = ref<WeatherCity[]>([])
const currentId = ref('')
const data = ref<WeatherData | null>(null)
const loading = ref(false)

const unit = ref<'C' | 'F'>('C')

/** 自动刷新间隔（分钟），与天气页共用 settings.weather.refreshMin。
 *  挂件是常驻窗口、不会重新挂载，也没有父页面广播刷新，只靠 onMounted 取一次的话
 *  「更新于」会一直停在上次取数时间，所以卡片自己走表 + 窗口重新可见时补一次。 */
const refreshMin = ref(5)
let autoTimer = 0

function temp(c: number | undefined): string {
  if (c == null || !Number.isFinite(c)) return '—'
  return String(unit.value === 'F' ? Math.round(c * 9 / 5 + 32) : Math.round(c))
}

/** 取数时间距今多久：标题旁只显示「N 分钟前」，比「本地缓存」更能说明数据新不新 */
const nowTick = ref(Date.now())
let tickTimer = 0
/** 上次发起取数的时间：失败时 fetchedAt 不前进，用它避免焦点抖动把请求打爆 */
let lastTry = 0
/** 同一时刻只取一次：定时器、窗口唤醒、库广播可能同时触发，叠起来会连续打网络 */
let inflight = false
const fetchedAgo = computed(() => {
  // 依赖 nowTick 才会随时间走动，否则卡片停在那里一直显示打开时的分钟数
  const tick = nowTick.value
  const t = data.value?.fetchedAt
  if (!t || !Number.isFinite(t)) return '刚刚'
  const min = Math.max(0, Math.floor((tick - t) / 60000))
  if (min < 1) return '刚刚'
  if (min < 60) return min + ' 分钟前'
  const h = Math.floor(min / 60)
  return h < 24 ? h + ' 小时前' : Math.floor(h / 24) + ' 天前'
})
const fetchedTitle = computed(() => {
  const t = data.value?.fetchedAt
  if (!t) return ''
  const abs = new Date(t).toLocaleString('zh-CN', { hour12: false })
  return data.value?.fromCache ? `显示 ${abs} 的缓存（本次取数失败）` : `更新于 ${abs}`
})

const chips = computed(() => cities.value.slice(0, 3))
const precip = computed(() => {
  const list = data.value?.hourly ?? []
  const head = list.slice(0, 1)[0]
  return head ? head.pop + '%' : '—'
})
const rainBars = computed(() => {
  const list = data.value?.hourly ?? []
  return list.slice(0, 3).map((h) => ({ key: h.time, pop: Number(h.pop) || 0, height: Math.max(4, Math.min(26, Math.round((Number(h.pop) || 0) / 100 * 26))) }))
})
const iconHref = computed(() => {
  const cond = String(data.value?.now.cond || '')
  if (cond.indexOf('雨') >= 0) return '#i-rain'
  if (cond.indexOf('雷') >= 0) return '#i-thunder'
  if (cond.indexOf('晴') >= 0) return '#i-sun'
  if (cond.indexOf('阴') >= 0) return '#i-cloud'
  return '#i-partly'
})

async function load(id?: string, silent = false, force = false) {
  if (!hasBridge() || inflight) return
  inflight = true
  lastTry = Date.now()
  if (!silent) loading.value = true
  try {
    if (!cities.value.length) cities.value = await call(() => bridge().weather.cities(), [] as WeatherCity[])
    const target = id || currentId.value || (cities.value.find((c) => c.home) || cities.value[0] || { id: '' }).id
    if (!target) return
    currentId.value = target
    // 设置先读：取数失败时也要把刷新间隔对齐到用户配置，否则会一直用默认 5 分钟
    try {
      const s = await call(() => bridge().settings.get('weather'), null)
      const cfg = s as { unit?: 'C' | 'F'; refreshMin?: number } | null
      if (cfg?.unit === 'F' || cfg?.unit === 'C') unit.value = cfg.unit
      const rm = Math.max(1, Number(cfg?.refreshMin || 5))
      if (rm !== refreshMin.value) refreshMin.value = rm
    } catch (e) {
      log.warn('home.weather', '读取天气设置失败', e)
    }
    const w = await call(() => bridge().weather.fetch({ cityId: target, force }), null as unknown as WeatherData)
    if (w) data.value = w
  } catch (e) {
    log.exception('home.weather', e)
  } finally {
    inflight = false
    loading.value = false
  }
}

function pick(c: WeatherCity) {
  if (c.id === currentId.value) return
  currentId.value = c.id
  void load(c.id)
}

function open() { void router.push('/weather') }
/** 定时静默刷新：不显示 n-spin，避免挂件每几分钟闪一次 */
function scheduleAuto() {
  if (autoTimer) window.clearInterval(autoTimer)
  autoTimer = window.setInterval(() => { void load(undefined, true, true) }, Math.max(1, refreshMin.value) * 60000)
}
/** 窗口重新可见/获得焦点时补一次：后台窗口的定时器会被 WebView2 节流，醒来先看数据是否过期 */
function refreshIfStale() {
  if (!hasBridge()) return
  const t = Math.max(data.value?.fetchedAt ?? 0, lastTry)
  if (Date.now() - t >= Math.max(1, refreshMin.value) * 60000) void load(undefined, true, true)
}
function onVisibility() { if (!document.hidden) refreshIfStale() }

onMounted(() => {
  void load()
  // 30 秒一跳：卡片常驻首页/挂件不重载，分钟数也不会停在打开时的值
  tickTimer = window.setInterval(() => { nowTick.value = Date.now() }, 30000)
  scheduleAuto()
  window.addEventListener('focus', refreshIfStale)
  document.addEventListener('visibilitychange', onVisibility)
})
onBeforeUnmount(() => {
  if (tickTimer) window.clearInterval(tickTimer)
  if (autoTimer) window.clearInterval(autoTimer)
  window.removeEventListener('focus', refreshIfStale)
  document.removeEventListener('visibilitychange', onVisibility)
})
const refreshTick = useHomeCardRefresh('weather')
// 手动刷新（卡片菜单/首页刷新按钮）要真的走网络，不能拿 5 分钟内的缓存糊弄
// 库广播引起的刷新只读缓存：force 取数会写 weather_cache，写库又会广播 data-changed，
// 首页 refreshCard 再把令牌 +1，就变成「取数 → 写库 → 广播 → 再取数」的死循环。
watch(refreshTick, () => { void load(undefined, true, false) })
watch(refreshMin, scheduleAuto)
</script>

<template>
  <n-card size="small" class="hc-card hc-card-weather">
    <template #header>
      <div class="hc-head">
        <!-- 只有标题文字进天气页，卡片其它区域不跳转 -->
        <n-button text size="small" @click="open">天气<template v-if="data?.name"> · {{ data.name }}</template></n-button>
        <span v-if="data" class="hc-status" :title="fetchedTitle"><i class="hc-dot" :class="data.fromCache ? 'is-warn' : 'is-ok'" />{{ fetchedAgo }}</span>
      </div>
    </template>
    <template #header-extra>
        <div class="hc-head-actions">
          <HomeCardMenu module="weather" />
        </div>
      </template>

    <n-spin :show="loading">
      <div class="hc-wx-chips">
        <n-button
          v-for="c in chips"
          :key="c.id"
          size="tiny"
          :type="c.id === currentId ? 'primary' : 'default'"
          :ghost="c.id !== currentId"
          @click.stop="pick(c)"
        >{{ c.name }}</n-button>
      </div>

      <n-empty :show-icon="false" v-if="!data" size="small" description="暂无天气数据" />
      <template v-else>
        <div class="hc-wx-main">
          <svg class="hc-wx-icon" viewBox="0 0 24 24"><use :href="iconHref" /></svg>
          <div>
            <div class="hc-wx-temp">{{ temp(data.now.temp) }}<sub>°</sub></div>
            <div class="hc-muted">{{ data.now.cond }} · 体感 {{ temp(data.now.feel) }}°</div>
          </div>
        </div>
        <div class="hc-wx-facts">
          <div><span class="hc-muted">湿度</span><strong>{{ data.now.humidity }}%</strong></div>
          <div><span class="hc-muted">风速</span><strong>{{ data.now.wind }}</strong></div>
          <div><span class="hc-muted">降水</span><strong>{{ precip }}</strong></div>
        </div>
        <div class="hc-rain">
          <span class="hc-muted">未来 3 小时</span>
          <i v-for="b in rainBars" :key="b.key" :style="{ height: b.height + 'px' }" :title="b.pop + '%'"></i>
        </div>
      </template>
    </n-spin>

    <template #footer>
      <span class="hc-muted">多城市切换与逐小时预报 · 点标题进天气页</span>
    </template>
  </n-card>
</template>
