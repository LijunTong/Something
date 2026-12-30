import { defineStore } from 'pinia'
import { call, bridge, hasBridge, plain, IpcError } from '@/lib/ipc'
import { log } from '@/lib/logger'
import type {
  AllSettings,
  FeedApi,
  FeedItem,
  NotifyCounts,
  ScheduleRow,
  TodoListRow,
  TodoRow,
  TodoStats
} from '@/types/api'

interface State {
  ready: boolean
  loading: boolean
  error: string | null
  todos: TodoRow[]
  todoLists: TodoListRow[]
  todoStats: TodoStats | null
  settings: AllSettings | null
  runtime: { version: string; engine?: string; platform?: string; arch?: string; dataDir?: string; dbFile?: string; schemaVersion?: number } | null
  /** 信息流未读数：只做侧栏角标展示，正文列表仍归信息流页 */
  feedUnread: number
  /** 通知未读数：侧栏「通知」角标，与通知页、首页卡片同一口径 */
  noticeUnread: number
  /** 今天的日程条数：侧栏「日程」角标，与托盘同一口径（只数本地今天） */
  scheduleToday: number
  /** 未读邮件数：侧栏「邮件」角标，与托盘同一口径（只数未读） */
  mailUnread: number
}

/** 通知事件订阅的取消函数：应用生命周期内常驻，重复 init（HMR）时先解绑再挂，避免叠加监听 */
let offNoticeEvent: (() => void) | null = null

/** 本地日期键（YYYY-M-D）：用来判断是否跨过零点 */
function todayKey(): string {
  const d = new Date()
  return `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`
}

/**
 * 跨天守卫：侧栏「日程」角标只数今天，零点后要自己归零。
 * 每分钟对一次日期键（纯本地计算，不发 IPC），变了才重新统计一次。
 */
let dayGuardTimer: ReturnType<typeof setInterval> | null = null

export const useAppStore = defineStore('app', {
  state: (): State => ({
    ready: false,
    loading: false,
    error: null,
    todos: [],
    todoLists: [],
    todoStats: null,
    settings: null,
    runtime: null,
    feedUnread: 0,
    noticeUnread: 0,
    scheduleToday: 0,
    mailUnread: 0
  }),

  getters: {
    pendingCount: (s) => s.todos.filter((t) => t.status === '未开始' || t.status === '进行中').length,
    doneCount: (s) => s.todos.filter((t) => t.status === '已完成').length,
    themeMode: (s): '浅色' | '深色' | '跟随系统' => s.settings?.appearance?.theme ?? '浅色',
    fontMode: (s): '小' | '中' | '大' => s.settings?.appearance?.font ?? '小'
  },

  actions: {
    /** 启动：先取设置与运行时信息，再灌首批数据。 */
    async init() {
      if (!hasBridge()) {
        this.error = '未在 Tauri 中运行，IPC 不可用'
        this.ready = true
        return
      }
      this.loading = true
      try {
        const [settings, runtime] = await Promise.all([call(() => bridge().settings.all(), null as unknown as AllSettings), call(() => bridge().system.info(), {
          version: 'dev',
          appVersion: 'dev',
          platform: 'win32',
          arch: 'x64',
          engine: 'tauri',
          electronVersion: null,
          dataDir: '',
          dbFile: '',
          schemaVersion: 0,
        })])
        this.settings = settings
        this.runtime = runtime
        await this.refreshTodos()
        // 未迁移的域（feed / notification）在 Tauri 版会抛错，这里逐个兜住，
        // 不让角标数据缺失把整个启动流程中断。
        await this.refreshFeedUnread().catch((e) => log.exception('store.feedUnread', e))
        await this.refreshNoticeUnread().catch((e) => log.exception('store.noticeUnread', e))
        await this.refreshScheduleToday().catch((e) => log.exception('store.scheduleToday', e))
        await this.refreshMailUnread().catch((e) => log.exception('store.mailUnread', e))
        // 跨天守卫：HMR 重复 init 时先清掉旧定时器，避免叠加
        if (dayGuardTimer) clearInterval(dayGuardTimer)
        let dayKey = todayKey()
        dayGuardTimer = setInterval(() => {
          const next = todayKey()
          if (next === dayKey) return
          dayKey = next
          void this.refreshScheduleToday().catch((e) => log.exception('store.scheduleToday', e))
        }, 60_000)
        // 这些域写库后会改变「通知」的派生条目（日程提醒、逾期待办、重要邮件、天气播报），
        // 只刷 todo 不够，角标会停在旧数字。
        // settings 也要算：关掉「通知 › 某模块」后，该模块的历史行与派生条目会被过滤掉，角标得跟着降。
        const noticeSources = new Set(['notification', 'schedule', 'todo', 'mail', 'weather', 'pomodoro', 'settings'])
        bridge().onDataChanged((p) => {
          if (p.domain === 'todo') void this.refreshTodos()
          if (p.domain === 'settings') void this.refreshSettings()
          if (p.domain === 'schedule') void this.refreshScheduleToday().catch((e) => log.exception('store.scheduleToday', e))
          if (p.domain === 'mail') void this.refreshMailUnread().catch((e) => log.exception('store.mailUnread', e))
          // 兜住：这条订阅会被每次写库广播触发，未捕获会变成 unhandledrejection（日志里"promise [object Object]"）
          if (noticeSources.has(p.domain)) void this.refreshNoticeUnread().catch((e) => log.exception('store.noticeUnread', e))
        })
        // 后台推送（天气整点播报、番茄钟相位跃迁、日程到点提醒）由 Rust 线程直接写库并 emit
        // notification-event，不经过 api_call，所以上面收不到 data-changed；
        // 侧栏角标必须挂这条事件，否则新通知来了数字不动，直到重启才刷新。
        offNoticeEvent?.()
        offNoticeEvent = bridge().notification.onEvent(() => {
          void this.refreshNoticeUnread().catch((e) => log.exception('store.noticeUnread', e))
        })
        this.ready = true
      } catch (e) {
        this.error = e instanceof IpcError ? e.message : String(e)
        log.exception('store.init', e)
        this.ready = true
      } finally {
        this.loading = false
      }
    },

    async refreshTodos() {
      const [todos, lists, stats] = await Promise.all([
        call(() => bridge().todo.list({}), [] as TodoRow[]),
        call(() => bridge().todo.lists(), [] as TodoListRow[]),
        call(() => bridge().todo.stats(), { pending: 0, done: 0, overdue: 0, focusSeconds: 0 })
      ])
      this.todos = todos
      this.todoLists = lists
      this.todoStats = stats
    },

    /** 侧栏「信息流」角标用：只取未读条数，失败时保持原值 */
    async refreshFeedUnread() {
      const feed = (bridge() as unknown as { feed?: FeedApi }).feed
      if (!feed) return
      const rows = await call(() => feed.items({ kind: 'unread' }), [] as FeedItem[])
      this.feedUnread = rows.length
    },

    setFeedUnread(n: number) {
      this.feedUnread = n
    },

    /** 侧栏「日程」角标：与托盘 counts() 同口径，只数本地今天（零点到次日零点） */
    async refreshScheduleToday() {
      const now = new Date()
      const from = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
      const to = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime()
      const rows = await call(() => bridge().schedule.range({ from, to }), [] as ScheduleRow[])
      this.scheduleToday = rows.length
    },

    /** 侧栏「邮件」角标：与托盘同口径，只数未读（不含已禁用账户）。
        走专口的 unreadCount，避免 mail.list 把全部未读邮件的正文（body_html / body_text）拉一遍。 */
    async refreshMailUnread() {
      const n = await call(() => bridge().mail.unreadCount(), 0)
      this.mailUnread = Number(n) || 0
    },

    /** 侧栏「通知」角标：与通知页 counts.unread 同源 */
    async refreshNoticeUnread() {
      const r = await call(() => bridge().notification.counts(), null as unknown as NotifyCounts)
      this.noticeUnread = r ? r.unread : this.noticeUnread
    },

    async refreshSettings() {
      this.settings = await call(() => bridge().settings.all(), null as unknown as AllSettings)
    },

    async addTodo(title: string, extra?: Partial<TodoRow>) {
      // extra 可能来自 ref/computed，直接跨 IPC 会带 Proxy。
      const dto: Partial<TodoRow> & { title: string } = plain({ title, priority: '重要不紧急', status: '未开始', ...extra })
      const row = await call(() => bridge().todo.create(dto))
      await this.refreshTodos()
      return row
    },

    async toggleTodo(id: string) {
      await call(() => bridge().todo.toggle(id))
      await this.refreshTodos()
    },

    async updateTodo(dto: Partial<TodoRow> & { id: string }) {
      await call(() => bridge().todo.update(plain(dto)))
      await this.refreshTodos()
    },

    async removeTodo(id: string) {
      await call(() => bridge().todo.remove(id))
      await this.refreshTodos()
    },

    /** 批量删除待办，返回实际删除条数 */
    async removeTodos(ids: string[]) {
      const res = await call(() => bridge().todo.removeMany({ ids }), { count: 0 })
      await this.refreshTodos()
      return res
    },

    /** 新建清单（同名会复用已有清单），返回落库后的清单行 */
    async createTodoList(name: string) {
      const row = await call(() => bridge().todo.createList({ name }), null as TodoListRow | null)
      await this.refreshTodos()
      return row
    },

    /** 修改清单名称；默认清单同样允许改名 */
    async updateTodoList(id: string, name: string) {
      const row = await call(() => bridge().todo.updateList({ id, name }), null as TodoListRow | null)
      await this.refreshTodos()
      return row
    },

    /** 删除清单：清单下的待办迁移到默认清单，返回迁移条数与承接清单 */
    async removeTodoList(id: string) {
      const res = await call(() => bridge().todo.removeList(id), null as { count: number; defaultList: TodoListRow | null } | null)
      await this.refreshTodos()
      return res
    },

    async addSubtask(todoId: string, title: string) {
      await call(() => bridge().todo.addSubtask({ todoId, title }))
      await this.refreshTodos()
    },

    async toggleSubtask(id: string) {
      await call(() => bridge().todo.toggleSubtask(id))
      await this.refreshTodos()
    },

    async saveSettings(patch: Partial<AllSettings>) {
      this.settings = await call(() => bridge().settings.set(plain(patch)))
    }
  }
})
