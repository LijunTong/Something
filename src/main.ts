import { createApp } from 'vue'
import { nextTick } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import router from './router'
import { useAppStore } from './stores/app'
import { log } from './lib/logger'
import { installTauriBridge } from './api/tauri'
import './styles/index.css'
import './styles/design-system.css'

// Tauri 2 版：先把 window.api 装好，再挂载应用（旧版里由 preload 注入，这里无需动作）。
installTauriBridge()

const app = createApp(App)
const pinia = createPinia()

// 全局错误兜底：把未捕获异常打到控制台并落到页面角标，
// 避免宿主把 'Illegal invocation' 之类直接弹成系统对话框。
app.config.errorHandler = (err, _instance, info) => {
  const msg = err instanceof Error ? err.message : String(err)
  log.exception('vue', err, info)
  window.dispatchEvent(new CustomEvent('app:error', { detail: { message: msg, info } }))
}
window.addEventListener('unhandledrejection', (e) => {
  const msg = e.reason instanceof Error ? e.reason.message : String(e.reason)
  log.exception('promise', e.reason, 'unhandledrejection')
  window.dispatchEvent(new CustomEvent('app:error', { detail: { message: msg, info: 'unhandledrejection' } }))
})
window.addEventListener('error', (e) => {
  log.exception('window', e.error ?? e.message, e.filename ? e.filename + ':' + e.lineno : 'resource')
})

app.use(pinia)
app.use(router)
// 等首次路由解析完再挂载：此前先挂载，此刻 route.meta 还是空（bare 未定），
// Shell 会按「非 bare」渲染出侧栏，在加载期闪现一屏侧栏骨架（用户可见）。
// isReady 失败也要兜底挂载，别让应用永远白屏。
router.isReady().then(() => app.mount('#app'), () => app.mount('#app'))

// 启动耗时探针：dev 下把三段（模块就绪 / 已挂载 / 数据就绪）打到控制台，
// 便于分辨「慢在 vite 逐个下发模块」还是「慢在本地数据」。生产构建不输出。
const bootT0 = performance.now()
if (import.meta.env.DEV) console.info('[boot] 模块就绪 ' + Math.round(bootT0) + 'ms')

// index.html 里的首帧骨架块（避免挂载前白屏）不能在这里撤：
// 挂载只说明 Vue 起来了，懒加载的当前页组件可能还在下载，这时撤层会露出一片空白。
// 改成「本地数据就绪 + 首次导航把路由组件取回来 + 这一帧画完」再撤。
const store = useAppStore(pinia)
const dropBoot = () => {
  document.getElementById('boot')?.remove()
  if (import.meta.env.DEV) console.info('[boot] 骨架撤下 ' + Math.round(performance.now()) + 'ms')
}
if (import.meta.env.DEV) console.info('[boot] 已挂载 ' + Math.round(performance.now()) + 'ms')
void Promise.all([store.init(), router.isReady()]).then(() => nextTick(() => {
  if (import.meta.env.DEV) console.info('[boot] 本地数据与首页就绪 ' + Math.round(performance.now()) + 'ms')
  requestAnimationFrame(() => requestAnimationFrame(dropBoot))
}))
// 兜底：万一首屏某一步卡死，15 秒后也把骨架撤掉，别让应用永远停在骨架上。
setTimeout(dropBoot, 15000)

