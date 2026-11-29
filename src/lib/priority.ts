/**
 * 优先级 = 重要 × 紧急 四象限（v2.0.1 起）。
 * 与 Rust 侧 `domains/todo.rs` 的 QUADRANTS 必须逐字一致：project_task 与 todo 靠
 * sync_from_todo / sync_from_task 原样镜像这一列，两边取值不同步会直接写坏数据。
 */
export const QUADRANTS = ['紧急且重要', '重要不紧急', '紧急不重要', '不紧急不重要'] as const
export type Quadrant = (typeof QUADRANTS)[number]
export const DEFAULT_QUADRANT: Quadrant = '重要不紧急'

/** 每个象限的一行解释，四象限标题右侧与表单提示共用 */
export const QUADRANT_HINT: Record<Quadrant, string> = {
  紧急且重要: '立即处理',
  重要不紧急: '规划执行',
  紧急不重要: '委派他人',
  不紧急不重要: '考虑删减'
}

/** v2.0.0 及以前只有 高/中/低；后端迁移已改写历史数据，这里是旧库/旧调用方的兜底 */
const LEGACY: Record<string, Quadrant> = {
  高: '紧急且重要',
  中: '重要不紧急',
  低: '不紧急不重要'
}

export function quadrantOf(raw: string | null | undefined): Quadrant {
  if (!raw) return DEFAULT_QUADRANT
  if ((QUADRANTS as readonly string[]).includes(raw)) return raw as Quadrant
  return LEGACY[raw] ?? DEFAULT_QUADRANT
}

export function isImportant(raw: string | null | undefined): boolean {
  const q = quadrantOf(raw)
  return q === '紧急且重要' || q === '重要不紧急'
}

export function isUrgent(raw: string | null | undefined): boolean {
  const q = quadrantOf(raw)
  return q === '紧急且重要' || q === '紧急不重要'
}

/** 两个开关 → 象限取值；详情抽屉里改「重要/紧急」时用它组新值 */
export function quadrantFrom(important: boolean, urgent: boolean): Quadrant {
  if (important && urgent) return '紧急且重要'
  if (important) return '重要不紧急'
  if (urgent) return '紧急不重要'
  return '不紧急不重要'
}

export function quadrantOptions(): Array<{ label: string; value: Quadrant }> {
  return QUADRANTS.map((q) => ({ label: q, value: q }))
}
