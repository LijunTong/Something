# 归档（Electron 1.x 时期）

这里的文档与截图属于 **Electron + better-sqlite3** 的 v1.x 时代，2.0.0 起项目已迁移为 **Tauri 2 + Vue 3**，内容与当前实现不一致，仅作历史留档，**不要照此开发**。

当前有效的文档：

- [README.md](../../README.md)
- [功能说明.md](../功能说明.md)
- [技术实现.md](../技术实现.md)
- 修复计划-2.0.1.md：已移到 [docs/design/](../design/修复计划-2.0.1.md)（仍在维护，未归档）
- [AGENTS.md](../../AGENTS.md)

| 归档项 | 原内容 | 为什么不再适用 |
| --- | --- | --- |
| `implementation-plan.md` | Electron 版逐屏映射与数据模型 | 主进程换 Rust，服务层路径全变 |
| `M0-基座交付.md` | 基座里程碑（`electron/services/*.cjs`） | 服务层已删除 |
| `M1-主链路交付.md` | 主链路里程碑（`electron/services/*.cjs`） | 同上 |
| `功能清单.md` | v1.0.3 功能清单（含已移除的快递模块） | 功能范围与实现均已变化 |
| `更新功能开发验证.md` | Electron 版更新验证脚本说明 | 更新走 Tauri updater + NSIS |
| `design/*.md` | 各模块 v1 设计稿（12 份） | 布局与数据模型已被 v2 取代；视觉基准改为 `design/toolkit/` 原型 + `src/theme/naive.ts` |
| `screenshots-v1/*.png` | v1 界面截图（9 张） | 当前截图见 `docs/screenshots/v2/` |

保留在 `docs/` 下的 `feature-design.md`、`feature-list.mcp.json` 是产品规划类材料，不含引擎细节，未随迁移失效。
