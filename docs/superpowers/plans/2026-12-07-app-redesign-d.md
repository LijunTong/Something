# 应用重设计 D「现代工具」实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 按 `docs/superpowers/specs/2026-12-07-app-redesign-d-design.md` 把全部 11 页 + 挂件换肤为 D「现代工具」视觉系统（深蓝黑玻璃卡 + accent 驱动靛紫渐变），功能一个不减，每页常驻控件 ≤5。

**Architecture:** 令牌层一次性替换（App.vue 单一 dPalette + naive.ts 重定基），外壳 Shell.vue 重写为 52px 顶栏（无侧栏，更多=下拉），随后按页换肤——每页任务只重写该页 CSS 的外观段并保留全部既有逻辑/事件/IPC 调用。共享组件（AppTabs/AppSelect/AppButton 等）统一换 D 皮肤后各页复用。

**Tech Stack:** Vue 3 `<script setup>` + TS、Naive UI 2.45、grid-layout-plus（首页拖拽网格保留）、无头 CDP 验证（Node 内置 fetch/WebSocket，禁 playwright）。

**Spec:** `docs/superpowers/specs/2026-12-07-app-redesign-d-design.md`（阅读本计划必须同读 spec；逐页规格以 spec §3 为准，本文不重复页面结构，只定文件、名称、数值与验收断言。）

## Global Constraints

- 数据层/IPC/`window.api` 白名单零改动；视图组件不出现 SQL。
- 功能一个不减：被"收进菜单"的每个入口必须在目标菜单中可达（验收逐项点名）。
- 自写 CSS 颜色一律走令牌（唯一例外：`tokens.css`、`App.vue` 的 dPalette、`theme/naive.ts`）；页面 CSS 禁止出现裸 hex（rgba 白系玻璃值统一由 App.vue 注入 `--glass/--glass-line/--hairline`）。
- UI 文案全部中文；中文最小 12px；等宽英文装饰字（REMAIN 等）改中文。
- 深色与浅色都必须可读（正文对比 ≥4.5:1）；浅色是独立调色板，不是反转。
- 每任务收尾：`npx vue-tsc --noEmit` 通过 + `npm run build` 通过；涉及页面的任务另跑无头 CDP（spawn `D:/Softwares/Something/something-dev.exe`，`TK_DATA_DIR=tmp/probe-d2-data`，`WEBVIEW2_USER_DATA_FOLDER=C:\tmp\wv-d2`，`TK_PROBE_HIDDEN=1`，端口 9351，断言用 `Runtime.evaluate`）；主进程不动则无需 cargo。
- 提交信息以 `Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>` 结尾；提交前 `git status` 核对只含本任务文件。
- 验证脚本放 `tmp/`（已 gitignore），文件名 `probe-d2-*.mjs`。

## Review Focus

1. **用户自定义强调色 ≠ 靛紫**（如存量默认金 `#d2a24c`）：渐变第二停靠点、光晕、投影必须全部从 accent 派生，不得残留靛紫硬编码 → Task 1 探针断言：以 accent=`#d2a24c` 启动，`getComputedStyle(document.documentElement).getPropertyValue('--primary')` 为金色系，且全页无 `#6e7bff` 字面量命中。
2. **浅色主题**：玻璃卡变白卡后文字仍可读 → Task 1 注入浅色调色板；每个页面任务探针加一条浅色截图 + `--text` 对背景对比 ≥4.5（用 `contrast` 断言表达式）。
3. **窄窗 <960**：首页 7 卡网格、待办/信息流/邮件三栏必须塌成单列且无横向滚动 → Task 5/6/11/12 探针在 900×700 下断言 `scrollWidth<=clientWidth`。
4. **全新空库**（无待办/无邮件账户/无城市/无报告）：每页空态可读不白屏 → Task 5–15 探针统一先跑空库再跑种子库。
5. **超长内容**（80 字任务标题、300 字摘要）：列表行单行省略、卡内滚动，不得撑破玻璃卡 → Task 6/11/12 探针注入长文断言 `scrollHeight<=clientHeight+2` 于列表容器。

---

### Task 1: D 令牌层（App.vue + tokens.css）

**Files:**
- Modify: `src/App.vue`（删除 `editorialPalette`、`graphitePalette`、`GRAPHITE_PATHS/isGraphite` 分支；新增唯一 `dPalette(dark, accent)`）
- Modify: `src/styles/tokens.css`（:root 兜底值换成 D 浅色）
- Modify: `src/theme/naive.ts`（`lightOverrides`/`darkOverrides` common 重定基为 D：bodyColor/cardColor/popoverColor/borderColor/textColor1-3/inputColor 等，主色仍由 `accentPalette(accent)` 派生；圆角 `borderRadius:'16px'`）
- Delete: `src/theme/graphite.ts`（App.vue 改为始终 `:theme-overrides="overrides"`）
- Test: `tmp/probe-d2-tokens.mjs`（新建）

**Interfaces:**
- Produces（后续所有任务依赖的 CSS 变量，dark 取值）：`--bg #0c0e16`、`--surface rgba(255,255,255,.045)`、`--glass-line rgba(255,255,255,.08)`、`--hairline rgba(255,255,255,.05)`、`--surface-solid #171a22`（light `#ffffff`，浮层专用）、`--text #e7e9f4`、`--text-2 #c3c9ec`、`--muted #9aa0c0`、`--faint #7d84ab`、`--primary`（=accent 派生）、`--primary-2`（accent→紫端偏移）、`--hot #ff9d8a`、`--ok #40dcb4`、`--warn #f5b544`、`--on-primary #ffffff`、`--glow-strong rgba(primary,.20)`、`--glow-soft rgba(primary,.10)`、`--shadow-glow 0 4px 18px rgba(primary,.35)`、`--r-card 16px`、`--r-chip 10px`。浅色取值：bg `#f4f3f8`、surface `#ffffff`、glass-line `#e4e6f0`、hairline `#eef0f6`、text `#1c1e2a/#3c4054/#7a7f9a`、primary-2/光晕同规则派生。
- 派生规则：`--primary` = dark? `blendColor(accent,.30 提亮至对比≥4.5)` : accent；`--primary-2` = `mixColor(--primary, '#8a5cff', .45)`（紫端手感随 accent 变色）；光晕/投影 = primary 的 rgba。
- 迁移：`accent` computed 现有映射（`#c4441d/#141414 → …`）追加旧默认 `'#d2a24c' → '#6e7bff'`。

- [ ] **Step 1: 写失败探针** `tmp/probe-d2-tokens.mjs`：默认启动断言 `--primary`=`rgb(110,123,255)`、`.app-shell` 背景含 `radial-gradient`、无 `.sidebar`；再以 `settings.set({appearance:{...all.appearance, accent:'#d2a24c'}})` 重载断言 `--primary` 为金色（`g` 通道最高）且页面源码无 `#6e7bff` 字面量（`document.documentElement.outerHTML.includes('#6e7bff')===false` 仅限 style 属性）。
- [ ] **Step 2: 跑探针确认 FAIL**（当前是 graphite 金绿）。
- [ ] **Step 3: 实现**：按 Interfaces 改 App.vue/tokens.css/naive.ts，删 graphite.ts；`.app-shell` 背景改为 `radial-gradient(1100px 520px at 18% -8%, var(--glow-strong), transparent 60%), radial-gradient(900px 500px at 90% 110%, var(--glow-soft), transparent 55%), var(--bg)`。
- [ ] **Step 4: 探针 PASS** + `npx vue-tsc --noEmit` + `npm run build`。
- [ ] **Step 5: Commit** `feat(theme): D 令牌层与 accent 驱动派生`。

### Task 2: 外壳 Shell.vue 重写（52px 顶栏）

**Files:**
- Modify: `src/components/Shell.vue`（删 aside/SayingBar 挂载；nav=工作台/日程/待办/项目/信息流 + 更多(n-dropdown：番茄钟/邮件/通知/天气/周报/设置，带现有 badge 计数)；右端 ⌕ + 上下文＋（邮件页=「＋写邮件」走 `openWebmail`，其余 push /todo）+ 自绘窗口按钮组；保留滚动位置恢复、Ctrl+K、双击最大化、data-tauri-drag-region）
- Modify: `src/styles/app.css`（重写 .topbar/.top-nav/.top-actions 段为 52px 玻璃分隔线样式；删 .sidebar/.shell-compact/.shell-dark-page 段；`.shell-bare` 成为唯一形态）
- Modify: `src/components/SayingBar.vue` 不删（Task 5 移植到首页）
- Test: `tmp/probe-d2-shell.mjs`

**Interfaces:**
- Consumes: Task 1 令牌；`useAppStore` 的 feedUnread/noticeUnread/mailUnread/pendingCount/scheduleToday（角标迁到更多菜单项）。
- Produces: 路由不变；`route.meta.bare` 不再区分（全部页面单栏）。

- [ ] **Step 1: 失败探针**：断言 `document.querySelector('.sidebar')===null`、`.topbar` 高 52、更多菜单打开后含 番茄钟/邮件/通知/天气/周报/设置 六项、窗口三钮存在、顶栏含 `data-tauri-drag-region`。
- [ ] **Step 2: FAIL 确认** → **Step 3: 实现** → **Step 4: 探针 PASS** + typecheck/build；深浅两截截图存 `design/directions/shots/d2-shell-*.png`。
- [ ] **Step 5: Commit** `feat(shell): 52px 玻璃顶栏与更多菜单`。

### Task 3: 共享组件 D 换肤

**Files:**
- Modify: `src/components/ui/AppButton.vue`（primary=渐变+`--shadow-glow`；secondary=玻璃；danger=--hot 实心；radius 9/12）
- Modify: `src/components/ui/AppTabs.vue`（line 当前=白字600+2px `--primary` 下划线；pill 当前=`--primary` 8% 玻璃底；高度 34/30）
- Modify: `src/components/ui/AppSelect.vue`（触发器玻璃底 radius 10、高 28/34；面板 radius 12）
- Modify: `src/components/ui/AppMenu.vue`、`AppToastHost.vue`、`AppConfirm.vue`、`AppDrawer.vue`、`AppModal.vue`、`AppPopover.vue`（浮层底 `#171a22`（dark）/`#ffffff`（light）经 `--surface-solid` 新令牌；描边 `--glass-line`；radius 12）
- Modify: `src/styles/app.css`（.ui-toolbar/.ui-tool/.tag/.chip 段换 D 皮肤）
- Modify: `src/components/ui/AppModal.vue` 所用 `--surface-solid` 令牌在 Task 1 补充注入

**Interfaces:** Produces: 全站浮层统一走 `--surface-solid`（dark `#171a22` / light `#ffffff`）。
- [ ] **Step 1: 实现**（本任务无独立 DOM 断言，靠 Task 4+ 页面探针间接验证；typecheck/build 必过）。
- [ ] **Step 2: Commit** `feat(ui): 共享组件 D 皮肤`。

### Task 4: 首页 7 卡 D 皮肤（网格与拖拽不动）

**Files:**
- Modify: `src/styles/home.css`（masthead 段：问候 26px/650 + 日期/统计行 13px + 天气胶囊玻璃 chip；`.inst-grid .vgl-item` 玻璃卡 radius 16；删除 C 方向残留的 `.inst-board/.inst-r1/.wx-blocks 旧值`）
- Modify: `src/styles/cards.css`（各卡头 `.sec-h` 11px 大写标签、行 37px、mono 时间、渐进色统一走令牌）
- Modify: `src/components/home/*.vue` 7 张卡 + `MastheadWeather.vue`（模板零改动，仅类名不变；SayingBar 从 Shell 移植到刊头下沿）
- Test: `tmp/probe-d2-home.mjs`

**Interfaces:**
- Consumes: Task 1 令牌、useHomeLayout（拖拽网格）、useAutoRows。
- Produces: 首页 7 卡在深/浅、1440/900 与 900×700 下无横向滚动；隐藏卡空槽语义不变。

- [ ] **Step 1: 失败探针**：1440 断言 `.vgl-item[data-key]` 数量 7、卡圆角 16px、刊头含问候文本与天气 chip、900×700 断言 `scrollWidth<=clientWidth`；长标题种子（80 字）断言 `.b-todo .t` 单行省略（`clientHeight<=20`）。
- [ ] **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + 深浅截图 `d2-home-dark/light-1440.png` + typecheck/build。
- [ ] **Step 5: Commit** `feat(home): 7 卡玻璃网格与刊头`。

### Task 5: 待办页 D

**Files:**
- Modify: `src/styles/todo.css`（删除全部 `-graphite` 覆盖段与胶囊样式；新结构：左列三面板=视图/清单/筛选（玻璃小卡），右侧列表玻璃卡；幽灵添加行；`td-quad` 保留但入口收进筛选菜单项「四象限视图」）
- Modify: `src/views/Todo.vue`（模板结构按 spec：筛选菜单增「四象限视图/批量/清单管理」三项入口，原函数不动）
- Test: `tmp/probe-d2-todo.mjs`

**Interfaces:**
- Consumes: AppTabs(pill)/AppSelect/AppMenu；既有 quickAdd/onToggle/batch/quad 全部函数与深链 `?focus=`。
- Produces: 探针断言——新增一条（探针输入+回车）后 `.td-row` 数 +1；筛选菜单含「四象限视图」且点击后 `.td-quad` 可见；900 宽无横向滚动；空库空态可读。

- [ ] **Step 1: 失败探针**（含上述四断言 + 长文省略 + 深浅截图）→ **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + typecheck/build → **Step 5: Commit** `feat(todo): D 单列表与筛选收口`。

### Task 6: 日程页 D

**Files:**
- Modify: `src/styles/schedule.css`（周条玻璃块、时间轴事件玻璃圆角块、详情玻璃卡；删除 `-graphite` 段）
- Modify: `src/views/Schedule.vue`（仅类名/结构微调；月视图/日历分组/导出 ICS 入口移入页头「更多」n-dropdown，函数不动；点空白新建保留）
- Test: `tmp/probe-d2-schedule.mjs`

- [ ] **Step 1: 失败探针**：新建一条日程（走现有 IPC 调用）后 `.sc-ev` 数 +1；点事件后详情卡可见且含「开始专注」；月视图入口在页头菜单；900 宽无横向滚动；空库空态可读；深浅截图 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(schedule): D 周条时间轴与详情卡`。

### Task 7: 项目页 D（含看板）

**Files:**
- Modify: `src/styles/projects.css`（项目卡玻璃卡+渐变进度条 `linear-gradient(90deg,var(--primary),var(--primary-2))`；看板四列玻璃列；删 `-graphite` 段）
- Modify: `src/views/Projects.vue`、`src/components/project/TaskBoard.vue`（仅外观类名；新建/编辑/归档/删除/拖拽函数不动）
- Test: `tmp/probe-d2-projects.mjs`

- [ ] **Step 1: 失败探针**：新建项目后卡数 +1、进度条背景含 `linear-gradient`、切看板后 `.board-col` 数 4、拖拽换列后状态变更（IPC 断言）、空态/深浅截图 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(projects): D 卡片与看板`。

### Task 8: 番茄钟页 D

**Files:**
- Modify: `src/styles/pomodoro.css`（conic 环 `--primary 0 X%, rgba(255,255,255,.08) 0`；统计四格 mono；删 `-graphite` 段）
- Modify: `src/views/Pomodoro.vue`（环心「剩余」中文替代 REMAIN；逻辑/全屏不动）
- Test: `tmp/probe-d2-pomodoro.mjs`

- [ ] **Step 1: 失败探针**：开始后环心文字为「剩余」且每秒递减；统计四格存在；空库空态可读；全屏入口可见 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(pomodoro): D 计时环`。

### Task 9: 周报页 D

**Files:**
- Modify: `src/styles/reports.css`（4 格 mono KPI 行、正文玻璃卡、右侧备注/历史卡；删旧段）
- Modify: `src/views/Reports.vue`（KPI 由现有数据前端聚合，缺显示「—」；生成/导出/复制/打开目录功能不动，导出相关收进导出 chip ⋯）
- Test: `tmp/probe-d2-reports.mjs`

- [ ] **Step 1: 失败探针**：无报告时 KPI 显示「—」且有「生成周报」；生成后 KPI 数字非「—」；导出后「打开目录」可达 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(reports): D KPI 与正文卡`。

### Task 10: 信息流页 D

**Files:**
- Modify: `src/styles/feed.css`（左列视图文字列 + 分类 chip；列表玻璃卡；右阅读玻璃卡；窄窗阅读回全宽）
- Modify: `src/views/Feed.vue`（阅读从 Teleport 抽屉改为宽屏右栏/窄屏抽屉双形态：`window.innerWidth>=1100` 走内嵌卡，否则现有抽屉；函数与订阅管理抽屉不动）
- Test: `tmp/probe-d2-feed.mjs`

- [ ] **Step 1: 失败探针**：点列表项右栏出现且含 A±/收藏/转待办/原文四个动作；900 宽下阅读为全宽；空库空态可读；长标题/长摘要单行省略；搜索/批量/管理订阅可达；深浅截图 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(feed): D 三栏阅读`。

### Task 11: 邮件页 D

**Files:**
- Modify: `src/styles/mail.css`（三栏玻璃；回复渐变钮；删 `-graphite` 段）
- Modify: `src/views/Mail.vue`（收件规则/账户管理收进列表头 ⋯；其余抽屉不动）
- Test: `tmp/probe-d2-mail.mjs`

- [ ] **Step 1: 失败探针**：无账户空态引导可见；⋯ 菜单含 收件规则/账户管理；点列表项右侧阅读卡出现；长主题单行省略；深浅截图 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(mail): D 三栏邮箱`。

### Task 12: 通知页 D

**Files:**
- Modify: `src/styles/notice.css`（分组列表玻璃卡；状态 tab + 模块 chip + ⋯（全部已读/清除已读））
- Modify: `src/views/Notice.vue`（两个批量动作移入 ⋯ 菜单，确认弹窗逻辑不动）
- Test: `tmp/probe-d2-notice.mjs`

- [ ] **Step 1: 失败探针**：⋯ 菜单含两项且「全部已读」执行后未读数归 0；深链 `?focus=` 定位高亮；900 宽无横向滚动；空库空态可读；深浅截图 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(notice): D 分组通知`。

### Task 13: 天气页 D

**Files:**
- Modify: `src/styles/weather.css`（页头三 chip；当前卡大 mono 温度；24h chips/7 天列表玻璃卡；删 hero 渐变旧段——光晕交给全局画布）
- Modify: `src/views/Weather.vue`（单位/多城市/数据源收进 ⋯；其余函数不动）
- Test: `tmp/probe-d2-weather.mjs`

- [ ] **Step 1: 失败探针**：空库空态含「配置数据源/添加城市」；添加城市后当前卡出现 mono 温度；⋯ 菜单含 单位切换/多城市/数据源；900 宽无横向滚动；深浅截图 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(weather): D 天气卡组`。

### Task 14: 设置页 D

**Files:**
- Modify: `src/styles/settings.css`（左列文字导航、行内表单、右侧当前配置卡；主题缩略卡/强调色圆点换 D；删 `-graphite` 段）
- Modify: `src/views/Settings.vue`（撤下 `sidebarExpand` 行；其余 9 面板字段零改动）
- Test: `tmp/probe-d2-settings.mjs`

- [ ] **Step 1: 失败探针**：8 面板文字导航齐全且点击切换；切深色即时生效（`.app-shell` 背景变化）；主题预览缩略卡三张；无 `sidebarExpand` 字样 → **Step 2: FAIL** → **Step 3: 实现** → **Step 4: PASS** + build → **Step 5: Commit** `feat(settings): D 行内表单`。

### Task 15: 挂件窗口 + 收尾回归

**Files:**
- Modify: `src/styles/widget.css`、`src/views/Widget.vue`（紧凑玻璃卡、 mono 数字、「剩余」中文）
- Modify: `src/styles/home.css`（如 Task 4 遗留）
- Test: `tmp/probe-d2-final.mjs`（全站回归）

- [ ] **Step 1: 挂件探针**：`#/widget/todo` 与 `#/widget/schedule` 渲染、勾选回写主库、320×480 无溢出。
- [ ] **Step 2: 全站回归探针**：11 页 × 深/浅 两轮截图存 `design/directions/shots/d2-final-*.png`；每页断言 无 `console.error`、无横向滚动（1440/1024/900 三档）、空库与种子库各一轮；快捷键 N/Ctrl+K/Esc 各断言一次。
- [ ] **Step 3: 修正回归发现的问题**（逐项小提交）。
- [ ] **Step 4: `npx vue-tsc --noEmit` + `npm run build` + `npx tauri build --no-bundle` 全绿。
- [ ] **Step 5: Commit** `feat(widget): D 挂件皮肤` 与 `chore: D 全站回归收尾`。

---

## 交付说明

- 每任务独立可验收；Task 1–3 为底座（互为依托，按序执行），Task 4 起页面任务彼此独立、可乱序，但建议按编号（每号收尾都有可运行构建）。
- 旧「石墨」主题资产在 Task 1/2 移除；`docs/UI重构方案.md` 的响应式/验收矩阵继续作为回归依据。
