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
  <button class="mh-wx" type="button" @click="router.push('/weather')">
    <svg class="i" viewBox="0 0 24 24"><use :href="iconHref" /></svg>
    <template v-if="data">
      <span>{{ data.name }}</span>
      <b>{{ temp }}°</b>
      <span>{{ data.now.cond }}</span>
    </template>
    <span v-else>天气</span>
  </button>
</template>
