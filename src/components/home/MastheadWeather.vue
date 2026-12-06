<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { call, bridge, hasBridge } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { WeatherCity, WeatherData } from '@/types/api'

const router = useRouter()
const data = ref<WeatherData | null>(null)
const unit = ref<'C' | 'F'>('C')

const temp = computed(() => {
  const t = data.value?.now.temp
  if (t == null || !Number.isFinite(t)) return '—'
  return String(unit.value === 'F' ? Math.round(t * 9 / 5 + 32) : Math.round(t))
})
const iconHref = computed(() => {
  const cond = String(data.value?.now.cond || '')
  if (cond.indexOf('雨') >= 0) return '#i-rain'
  if (cond.indexOf('雷') >= 0) return '#i-thunder'
  if (cond.indexOf('晴') >= 0) return '#i-sun'
  if (cond.indexOf('阴') >= 0) return '#i-cloud'
  return '#i-partly'
})
const feelText = computed(() => {
  const v = data.value?.now.feel
  if (v == null || !Number.isFinite(v)) return '—'
  return String(unit.value === 'F' ? Math.round(v * 9 / 5 + 32) : Math.round(v)) + '°'
})
const humidityText = computed(() => {
  const v = data.value?.now.humidity
  return v == null || !Number.isFinite(v) ? '—' : Math.round(v) + '%'
})
const windText = computed(() => data.value?.now.wind || '—')

async function load() {
  if (!hasBridge()) return
  try {
    const cities = await call(() => bridge().weather.cities(), [] as WeatherCity[])
    const target = (cities.find((c) => c.home) || cities[0] || { id: '' }).id
    if (!target) return
    const s = await call(() => bridge().settings.get('weather'), null) as { unit?: 'C' | 'F' } | null
    if (s?.unit === 'F' || s?.unit === 'C') unit.value = s.unit
    const w = await call(() => bridge().weather.fetch({ cityId: target }), null as unknown as WeatherData)
    if (w) data.value = w
  } catch (e) {
    log.exception('home.masthead.weather', e)
  }
}

onMounted(load)
</script>

<template>
  <button class="wx-blocks" type="button" title="打开天气" @click="router.push('/weather')">
    <span class="wx-b">
      <span class="k">城市</span>
      <span class="v">{{ data ? data.name : '—' }}</span>
    </span>
    <span class="wx-b">
      <span class="k">当前</span>
      <span class="v big"><svg class="i" viewBox="0 0 24 24"><use :href="iconHref" /></svg>{{ temp }}°<small v-if="data"> {{ data.now.cond }}</small></span>
    </span>
    <span class="wx-b">
      <span class="k">体感</span>
      <span class="v">{{ feelText }}</span>
    </span>
    <span class="wx-b">
      <span class="k">湿度</span>
      <span class="v">{{ humidityText }}</span>
    </span>
    <span class="wx-b">
      <span class="k">风</span>
      <span class="v">{{ windText }}</span>
    </span>
  </button>
</template>
