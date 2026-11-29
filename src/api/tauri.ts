/**
 * Tauri 版 window.api 桥。
 *
 * 渲染层只认 `window.api.<domain>.<method>()`，返回值与 Electron 版同一套信封：
 *   { ok: true, data } | { ok: false, error: { code, message } }
 *
 * 这里用 Proxy 动态造出全部 domain/method，避免维护一份 115 个方法的清单；
 * 真正的方法白名单在 Rust 侧 api_call 的 match 里，未实现的一律回 NOT_MIGRATED，
 * 渲染层既有的 `call(..., fallback)` 会退化成默认值，不会白屏。
 */

type Envelope<T = unknown> = { ok: boolean; data?: T; error?: { code: string; message: string } }

type Internals = { invoke: (cmd: string, args?: unknown) => Promise<unknown> }

/** 订阅型方法（Electron 里靠 ipcRenderer.on），Tauri 版暂无事件推送，返回空取消函数。 */
const SUBSCRIPTION_PREFIX = /^(on|subscribe|watch|listen)/

/** preload 顶层订阅名 → Tauri 事件名（其余造空函数，避免调用方报错）。 */
const TOP_EVENTS: Record<string, string> = {
  onUpdateProgress: 'update-progress',
  onDataChanged: 'data-changed',
  onNavigate: 'app-navigate',
  onWindowMaximized: 'window-maximized',
  onWidgetDragOut: 'widget-drag-out',
}

/** 域内订阅：<domain>.<method> → Tauri 事件名。没登记的一律造空取消函数。 */
const DOMAIN_EVENTS: Record<string, string> = {
  'notification.onEvent': 'notification-event',
}

function internals(): Internals | null {
  const g = window as unknown as { __TAURI_INTERNALS__?: Internals }
  const it = g.__TAURI_INTERNALS__
  return it && typeof it.invoke === 'function' ? it : null
}

function call(domain: string, method: string, params?: unknown): Promise<Envelope> {
  const it = internals()
  if (!it) return Promise.resolve({ ok: false, error: { code: 'NO_TAURI', message: '不在 Tauri 环境' } })
  if (SUBSCRIPTION_PREFIX.test(method)) {
    // 订阅类：调用方拿到的是取消函数，先当无事件处理。
    return Promise.resolve({ ok: true, data: () => undefined })
  }
  return it
    .invoke('api_call', { domain, method, params: params === undefined ? null : params })
    .then((r) => r as Envelope)
    .catch((e: unknown) => ({
      ok: false,
      error: { code: 'INVOKE_FAILED', message: e instanceof Error ? e.message : String(e) },
    }))
}

function domainProxy(domain: string): Record<string, (p?: unknown) => Promise<Envelope>> {
  const cache = new Map<string, (p?: unknown) => Promise<Envelope>>()
  return new Proxy(
    {},
    {
      get(_target, method) {
        const key = String(method)
        if (key === 'then' || key === 'toJSON' || key === String(Symbol.toStringTag)) return undefined
        // 域内订阅：登记过的走真事件监听（返回取消函数），其余造空取消函数兜住调用。
        if (/^on[A-Z]/.test(key)) {
          const event = DOMAIN_EVENTS[`${domain}.${key}`]
          if (!event) return () => undefined
          return (cb: (payload: unknown) => void) => listen(event, cb)
        }
        let fn = cache.get(key)
        if (!fn) {
          fn = (p?: unknown) => call(domain, key, p)
          cache.set(key, fn)
        }
        return fn
      },
    },
  ) as Record<string, (p?: unknown) => Promise<Envelope>>
}

/**
 * 订阅 Tauri 事件（不引 @tauri-apps/api：直接调用内部 invoke）。
 * 返回取消函数；eventId 还没回来时调用取消，会在拿到后补一次 unlisten。
 */
function listen(event: string, cb: (payload: unknown) => void): () => void {
  const it = internals()
  if (!it) return () => undefined
  let eventId: number | null = null
  let dropped = false
  const g = window as unknown as { __TAURI_INTERNALS__?: Internals & { transformCallback?: (cb: (p: unknown) => void) => number } }
  const t = g.__TAURI_INTERNALS__
  // Tauri 把事件包成 { event, payload, id } 交给回调，业务层只要 payload
  const unwrap = (raw: unknown): unknown => {
    if (raw && typeof raw === 'object' && 'event' in (raw as Record<string, unknown>) && 'payload' in (raw as Record<string, unknown>)) {
      return (raw as { payload: unknown }).payload
    }
    return raw
  }
  const handler = typeof t?.transformCallback === 'function' ? t.transformCallback((raw) => cb(unwrap(raw))) : 0
  it.invoke('plugin:event|listen', { event, target: { kind: 'Any' }, handler })
    .then((id) => {
      eventId = typeof id === 'number' ? id : null
      if (dropped && eventId != null) {
        void it.invoke('plugin:event|unlisten', { event, eventId })
      }
    })
    .catch(() => undefined)
  return () => {
    dropped = true
    if (eventId != null) {
      void it.invoke('plugin:event|unlisten', { event, eventId })
    }
  }
}

export function isTauri(): boolean {
  return internals() !== null
}

/** 在挂载 Vue 之前调用一次：只有 Tauri 环境且渲染层还没有 api 时才注入。 */
export function installTauriBridge(): void {
  const g = window as unknown as { api?: unknown }
  if (!isTauri() || g.api) return
  const domains = new Map<string, Record<string, (p?: unknown) => Promise<Envelope>>>()
  g.api = new Proxy(
    {},
    {
      get(_target, domain) {
        const key = String(domain)
        if (key === 'then' || key === 'toJSON') return undefined
        // preload 顶层的 onXxx(cb) 是事件订阅：有对应事件的走真监听，其余返回空取消函数。
        if (/^on[A-Z]/.test(key)) {
          const event = TOP_EVENTS[key]
          if (!event) return () => () => undefined
          return (cb: (payload: unknown) => void) => listen(event, cb)
        }
        let d = domains.get(key)
        if (!d) {
          d = domainProxy(key)
          domains.set(key, d)
        }
        return d
      },
    },
  )
}
