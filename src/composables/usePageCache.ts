import { onActivated } from 'vue'

/**
 * 被 KeepAlive 缓存的页面在「再次进入」时补一次取数。
 *
 * 缓存保住的是滚动位置、筛选条件和选中项，数据本身仍可能被别处改过
 * （MCP、其他窗口、后台抓取），所以回到页面时按需重拉，避免看着是旧的。
 *
 * 首次挂载不触发（onActivated 在初次挂载时也会跑，此时 onMounted 已经取过数）。
 *
 * @param reload 页面自己的取数入口，例如 loadMails / load / refreshAll
 */
export function useRefreshOnActivate(reload: () => unknown): void {
  let first = true
  onActivated(() => {
    if (first) { first = false; return }
    void reload()
  })
}
