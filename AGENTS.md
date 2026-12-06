# AGENTS.md · 效率工具集

> 本文件是本项目的硬性开发约定。任何 AI 代理或开发者改动本项目前必须先读，且不得违反。
> 与通用偏好冲突时，以本文件为准。

---

## 一、组件：按场景选型，不强制 Naive UI

本项目处于 UI 重构期，组件选型以设计效果和交互质量为准，不再要求「Naive UI 有对应组件就必须用」。

- **优先复用**：复杂交互（表单校验、日期时间选择、下拉、可访问弹层、虚拟列表等）优先用 Naive UI，省去重复实现和无障碍细节。
- **允许自写**：只要设计需要，可以自写组件或自绘弹层/控件，不再需要「逐级降级」或写「试过三级」的证明。
- **自写组件的底线**：键盘可达（Tab/Enter/Esc）、焦点管理、遮罩点击关闭、空态/加载态、深浅色主题、1440×900 与窄窗口不溢出、无横向滚动；删除/覆盖等危险操作必须有确认。
- **层级**：自绘弹层用 Teleport 挂到 body，z-index 走统一令牌，避免和 Naive 弹层打架。
- **图标**：仍统一走 `src/components/Icons.vue` 的 SVG sprite；新增图标加 symbol。
- **不为了省事重复造轮子**：Naive UI 能直接满足且不牺牲视觉时，仍应优先用，减少维护成本。

---

## 二、样式：Naive 组件走主题，自写组件走令牌

### 2.1 自写组件可以写外观

自写组件/页面的 CSS 可以写颜色、边框、字号、圆角、阴影、动效；但必须引用 `src/App.vue` 注入的 CSS 变量（`--bg`、`--surface`、`--text`、`--muted`、`--border`、`--primary`、`--fs-*`、`--r-*` 等），不得写死十六进制或 px 字号。新增令牌先加到 `src/styles/tokens.css` 与 `src/App.vue` 的 `BASE_TOKENS`。

### 2.2 Naive UI 组件内部仍走主题

Naive 组件继续通过 `src/theme/naive.ts` 的 `lightOverrides` / `darkOverrides` 调整，不在页面 CSS 里覆盖 `.n-xxx`。这样切换深浅色/强调色时组件外观不会散。

### 2.2.1 原生能力例外

滚动条、选区等 Naive 覆盖不到的原生外观，允许在局部 CSS 写，但注释要说明「为什么这里没有主题变量可用」：

- 原生滚动条：`scrollbar-color` 与 `::-webkit-scrollbar`（例：`src/styles/home.css` 卡片内容区，默认隐形、悬停显形）。
- 定位高亮与一次性提示条：`src/styles/focus.css` 的目标行底色用 `var(--primary-soft)`，4 秒后自动消失。

### 2.3 禁止用 :deep 改 Naive 内部

**禁止**用 `:deep(.n-xxx)` 覆盖 Naive UI 组件内部样式。

遇到必须调整的情况：
1. 先查 Naive UI 是否有对应的主题变量（`common.*`、`Component.*`）；
2. 有 → 加到 `src/theme/naive.ts`；
3. 没有 → 说明理由，与需求方确认后才能破例，并在注释写明原因。

### 2.4 自写组件必须同时适配深浅色

所有自写组件都要在浅色/深色下检查；颜色一律用变量，不靠 JS 分支写死两套色值。新增颜色令牌时浅色、深色两套一起补。

---

## 三、样式文件组织

```
src/styles/
  tokens.css      首帧兜底令牌（:root）：页面挂载前用，避免闪一下默认色；
                  运行时的主题色/深色/字号由 App.vue 写入 <html>，见第五节
  index.css       全局重置 + 仅布局相关的公共类
  schedule.css    日程页独占的布局样式（周视图网格等）
  ...             其余按页面拆分，只放布局
```

规则：
- 页面级 CSS 可放布局与自写组件外观，但颜色/字号必须走令牌，不得写死。
- 公共外观只有两个出口（见 2.1/2.2）：Naive 组件进 `theme/naive.ts`，自写 CSS 用 `App.vue` 注入的 `--*` 变量，不在多处重复定义。
- 不再从 `design/toolkit/*.css` 直接复制外观样式到 `src/`；原型 CSS 只作视觉参照与令牌取值来源。

---

## 四、技术栈与架构约束

| 层 | 约束 |
| --- | --- |
| 桌面容器 | Tauri 2（Rust 主进程 + WebView2），渲染进程无 Node/Rust 直连权限 |
| UI | Vue 3 组合式 API + `<script setup lang="ts">` |
| 组件库 | Naive UI（2.45.x）按需引入，禁止整包 `import * as naive`；自写组件不限制，复杂交互优先复用 |
| 状态 | Pinia 薄层，只放 UI 态与视图缓存；**业务数据不进 Pinia 常驻** |
| 数据库 | SQLite（rusqlite，bundled），**只在 Rust 侧访问** |
| 通信 | 渲染进程只能通过 `window.api.<domain>.<method>()`（内部统一走 `api_call` 单命令），禁止页面直接 `invoke` 任意命令 |
| 校验 | 所有 `api_call` 入参在 Rust 侧按域校验，非法入参返回结构化 `{code,message}` |
| 语言 | 前端 TypeScript，禁止新增 `.js` 源文件；主进程为 Rust（`src-tauri/src/`） |

### 4.1 IPC 与数据访问铁律

1. **渲染进程不得直接读写数据库**，哪怕技术上可行。
2. 新增能力必须走：`window.api` 类型声明 → `src-tauri/src/api.rs` 白名单分派 → `domains/*.rs` → `db.rs`。
3. 每个 domain 一个 Rust 模块（`domains/<domain>.rs`），SQL 只写在模块里，视图组件里不出现 SQL。
4. 写操作统一包在 `db::with_tx()` 事务内。
5. 嵌套调用时用内部 `xxx_raw()` 避免重复开事务。

### 4.2 无 IPC 环境（浏览器预览）

所有 `call()` 必须提供 fallback，保证在没有 Tauri 容器（普通浏览器打开 `npm run dev`）时页面仍可渲染：

```ts
const rows = await call(() => window.api.todo.list({}), [] as TodoRow[])
```

禁止让 `window.api` 为 `undefined` 时直接白屏或抛错。

---

## 五、视觉基线

- 视觉标准以 `design/toolkit/*.html` + `*.css` 为准，布局结构、信息密度、元素顺序必须对齐原型。
- **主题是运行时可变的**：`设置 → 外观` 可切 浅色 / 深色 / 跟随系统、字号 小 / 中 / 大、强调色（预设或自定义 hex）。下面写的都是「浅色 + 中档字号 + 默认强调色」下的基准值，代码里一律不得写死颜色。

### 5.1 主色与强调色（唯一来源：设置里的 accent）

- 强调色默认 `#0f766e`，是**用户可改**的运行时值，不是常量。
- 链路：`src/App.vue:27` 读 `settings.appearance.accent` → `src/theme/naive.ts:192 accentPalette()` 派生 `common.primaryColor / primaryColorHover / primaryColorPressed / primaryColorSuppl / infoColor` → `src/App.vue:43 palette()` 同步成 CSS 变量 `--primary / --primary-2 / --primary-hover / --primary-soft / --primary-softer`。
- 深色下主色统一提亮：`blendColor(accent, 0.42)`（`src/App.vue:47`、`src/theme/naive.ts:208`），提亮后主色底上的文字改用 `--on-primary`（深墨色）。
- 组件里取色优先用变量（`--primary`、`var(--app-primary)`）或主题键（`Progress.fillColorInfo`），**不要**再把 `#0f766e` 当字面量到处写。

### 5.2 两套主题的基准值

| 项 | 浅色 | 深色 |
| --- | --- | --- |
| 画布 `--bg` | `#f5f7fa` | `#0f172a` |
| 卡片/浮层 `--surface` | `#ffffff` | `#1e293b` |
| 边框 `--border` | `#e5e7eb` | `#334155` |
| 强边框 `--border-strong` | `#cbd5e1` | `#475569` |
| 正文 `--text` | `#1f2937` | `#e2e8f0` |
| 次要文字 `--muted` | `#5f6b7a` | `#94a3b8` |
| 强调橙 `--accent` | `#c2410c` | `#fb923c` |
| 危险 `--danger` | `#dc2626` | `#f87171` |

### 5.3 字号、圆角、布局基准

- 组件字号随档位变化：`小 13px / 中 14px / 大 15px`（`src/theme/naive.ts:160 fontSizes`，默认档是「小」）。
- 自写样式的字号令牌由 `src/App.vue:35 BASE_TOKENS` 按 `0.93 / 1 / 1.07` 等比缩放，中档值：`--fs-11=12 / --fs-12=13 / --fs-13=14 / --fs-14=15 / --fs-title=21 / --fs-hero=46`。
- 圆角：卡片与弹窗 12px、控件与输入 8px、小控件 6px、表格 10px、标签 999px（胶囊）。
- 布局：侧栏 210px、顶栏 60px、卡片内边距 18px、卡片阴影 `0 1px 2px rgba(0,0,0,.03)`。

### 5.4 语义色与图标

- 蓝绿表示正常/本地/进行，橙色只表示提醒、到期、异常。
- 状态色按 WCAG AA 校准：成功 `#146c33`、警告 `#9a3412`、错误 `#b91c1c`（深色主题另有提亮值，见 `darkOverrides.common`）。
- 所有图标为线性 SVG，统一走 `<AppIcon>` / `<svg><use href="#i-xxx"/></svg>`。

---

## 六、验证要求

每次改动完成前必须执行：

```
npx vue-tsc --noEmit    # 类型检查通过
npm run build           # 构建通过
```

涉及页面的改动，还必须用 6.1 的无头方式跑一次真实渲染断言（脚本错误、元素是否存在、交互后的状态变化、对比度与布局）；主进程改动还要 `cargo build --release` 通过。

未验证不得声称完成；没跑就说「未验证」，不要写成通过。

### 6.1 自动化自测一律无头运行

**这是硬性规定。** 自测不许抢占用户桌面，也不许为测试引入重型依赖。

| 项 | 要求 |
| --- | --- |
| 启动方式 | 直接 spawn 构建产物 `src-tauri/target/release/something.exe`，用环境变量 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=PORT"` 开 CDP |
| 数据隔离 | `TK_DATA_DIR=<临时目录>` 让应用读测试库副本，**不碰真实 `%APPDATA%\Something`**；`WEBVIEW2_USER_DATA_FOLDER=C:\tmp\wv-<n>` 避免上一个实例的 profile 锁（报 `0x800700AA 请求的资源在使用中`） |
| 手动建窗 | WebView2 只在 GUI 会话里正常：从 `src-tauri/target/release/` 原地启动会 `E_UNEXPECTED`，必须先把 exe 复制到别处（如 `D:\Softwares\Something\something-dev.exe`）再跑 |
| 驱动方式 | CDP：`http://127.0.0.1:PORT/json/list` 取页面 `webSocketDebuggerUrl`（页面是 `tauri.localhost`），用 Node 内置 `fetch` / `WebSocket` 手写，**禁止**引入 playwright / puppeteer / selenium / cypress |
| 断言 | `Runtime.evaluate` + `awaitPromise: true, returnByValue: true`，表达式里用 `window.api.<domain>.<method>()` 直调，返回 JSON |
| 截图 | `Page.captureScreenshot`，隐藏窗口可用；需要视觉复核时用它，不要为了让窗口可见而打断用户 |
| 数据安全 | 测试不得改动用户数据；确需临时改（如换强调色、加挂件）必须在同一脚本末尾改回或删除，并再读一次确认 |
| 脚本位置 | 放仓库根的 `tmp/` 目录（已 gitignore），文件名随意；不再散落在仓库根目录，也不提交进仓库 |
| 反模式 | 不要用 Chromium 的 `--headless` 参数；不要在命令线程里同步 `WebviewWindowBuilder::build()`（会让 invoke 永久挂起），要用 `run_on_main_thread` |
| 结果自证 | 验证「窗口确实隐藏」：按窗口类名 `Tauri Window` 枚举再查 `IsWindowVisible`；`Get-Process ... MainWindowHandle` 会指向辅助窗口 `Tao Thread Event Target`，不可用作判据 |

只有断言对象本身依赖真实窗口（拖动、最大化、托盘、挂件窗口几何）时才允许带着可见窗口跑一次，并在结论里写明「该项为有窗验证」。

### 6.2 最小骨架（复制即用）

```js
import { spawn } from 'node:child_process'

const EXE = 'D:/Softwares/Something/something-dev.exe'   // 先从 target/release 复制过来
const PORT = 9229
const env = { ...process.env }
env.TK_DATA_DIR = 'E:/AIAgentWorkspace/Project/Something/tmp/probe-data'
env.WEBVIEW2_USER_DATA_FOLDER = 'C:\\tmp\\wv-probe'
env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = `--remote-debugging-port=${PORT}`

const child = spawn(EXE, [], { env, stdio: 'ignore' })
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let page = null
for (let i = 0; i < 60 && !page; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json()
    page = list.find((t) => t.type === 'page' && /tauri\.localhost/.test(t.url || '')) || null
  } catch (e) { /* 还没起来 */ }
  if (!page) await sleep(500)
}
if (!page) throw new Error('没拿到页面 target')
await sleep(2000)                                   // 等首页数据加载与首帧

const ws = new WebSocket(page.webSocketDebuggerUrl)
let seq = 0
const waiting = new Map()
ws.addEventListener('message', (e) => {
  const m = JSON.parse(e.data)
  if (m.id && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id) }
})
await new Promise((r) => ws.addEventListener('open', r))
const send = (method, params) => new Promise((res) => { const id = ++seq; waiting.set(id, res); ws.send(JSON.stringify({ id, method, params })) })

await send('Runtime.enable', {})
const out = await send('Runtime.evaluate', {
  expression: "(async()=>JSON.stringify({ hash: location.hash, todo: await window.api.todo.stats() }))()",
  awaitPromise: true, returnByValue: true
})
console.log(out.result.result.value)
ws.close()
child.kill()
```

---

## 七、反面清单（曾犯过，禁止重犯）

1. ❌ 自绘弹层不处理 Esc/遮罩关闭/焦点/层级 —— 自写可以，但这些底线必须有。
2. ❌ 自绘抽屉在窄窗口溢出、不能关闭 —— 自写可以，但要处理宽度、滚动和关闭。
3. ❌ 用原生 `<select>` 且不处理样式/键盘/移动端 —— 优先 `n-select`，自绘则要完整键盘与 ARIA。
4. ❌ 绕开原型 CSS 另写一套布局，导致结构与原型不一致 —— 必须复用原型布局结构。
5. ❌ 自写组件里写死十六进制或 px 字号 —— 必须走 `--*` 令牌（2.1）。
6. ❌ 用 `:deep(.n-xxx)` 覆盖 Naive 组件内部样式。
7. ❌ 单次写入超大文件导致内容被截断 —— 超过约 8KB 的内容分段追加写入，写完核对行数与末尾闭合标签。
8. ❌ 未经类型检查与构建就声称功能完成。
9. ❌ 跑自测时弹窗抢桌面、或为测试引入 playwright / puppeteer —— 一律走 6.1 的无头 CDP（`TK_DATA_DIR` 隔离数据）。