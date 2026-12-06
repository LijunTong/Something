/**
 * 天气 Hero 卡的「天气色」。
 *
 * 只提供一枚语义色，深浅色由 CSS 用 color-mix 混进 surface/bg：
 * 浅色下是淡淡的纸面染色，深色下是低亮度石墨染色，不再整块铺深棕。
 */

export type SkyTone = { tone: string }

/** 晴→暖金、多云→灰褐、阴→中性灰、雨→雾蓝、雷→灰紫、雪→冷青、雾→灰绿、霾→暖灰、沙尘→土金 */
export const SKY_TONES = {
  clear: { tone: '#d9a441' },
  partly: { tone: '#a99a7c' },
  cloudy: { tone: '#8a8f96' },
  rain: { tone: '#5b7fa6' },
  storm: { tone: '#75608f' },
  snow: { tone: '#7fa9bd' },
  fog: { tone: '#8a8f88' },
  haze: { tone: '#a08a6a' },
  dust: { tone: '#b08a52' }
} satisfies Record<string, SkyTone>

export type SkyKey = keyof typeof SKY_TONES

/**
 * 天气现象 → 天气色。判断顺序按「具体到笼统」：
 * 雷在雨前（雷阵雨），雪在雨前（雨夹雪按雪），雾霾沙尘各自成档，多云在晴前（晴间多云）。
 */
export function skyKey(cond: string): SkyKey {
  const c = String(cond || '').trim()
  if (!c) return 'partly'
  if (/雷/.test(c)) return 'storm'
  if (/雪|霰|冰雹|冻雨/.test(c)) return 'snow'
  if (/雨/.test(c)) return 'rain'
  if (/沙|尘/.test(c)) return 'dust'
  if (/雾/.test(c)) return 'fog'
  if (/霾|烟/.test(c)) return 'haze'
  if (/阴/.test(c)) return 'cloudy'
  if (/多云|少云|晴间|云/.test(c)) return 'partly'
  if (/晴/.test(c)) return 'clear'
  return 'partly'
}

export function skyTone(cond: string): SkyTone {
  return SKY_TONES[skyKey(cond)]
}
