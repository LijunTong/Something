// 每日一言的会话级状态：Shell 是每个页面各自包的一层，切路由会把它（连同顶栏）整块重建，
// 状态必须放在模块作用域，否则每换一次页面都会重新取一句，看起来像「切页面就刷新」。
import { ref } from 'vue'
import { bridge, call } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type { SayingItem } from '@/types/api'

const item = ref<SayingItem | null>(null)
const loading = ref(false)

/**
 * 取一句。
 * @param force 用户主动换一句（左键）时为 true；挂载时用 false，已有句子就复用。
 */
async function load(force = false) {
  if (loading.value) return
  if (!force && item.value) return
  loading.value = true
  try {
    const next = await call(() => bridge().saying.random(), null as SayingItem | null)
    if (next?.content) item.value = next
  } catch (e) {
    // 失败保留旧句子：顶栏不该为一句装饰文案报错
    log.warn('shell.saying', '每日一言获取失败', e)
  } finally {
    loading.value = false
  }
}

export function useSaying() {
  return { item, loading, load }
}
