-- 018：项目任务标签 + 周期报告
-- 标签：项目任务可挂多个标签，看板可按标签筛选（工作站的 tags/task_tags 对应实现）
CREATE TABLE IF NOT EXISTS project_tag (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  color TEXT,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS project_task_tag (
  task_id TEXT NOT NULL REFERENCES project_task(id) ON DELETE CASCADE,
  tag_id TEXT NOT NULL REFERENCES project_tag(id) ON DELETE CASCADE,
  PRIMARY KEY (task_id, tag_id)
);

CREATE INDEX IF NOT EXISTS idx_project_task_tag_tag ON project_task_tag(tag_id);
CREATE INDEX IF NOT EXISTS idx_project_task_status_due ON project_task(status, due_at);

-- 周期报告：自动汇总写 auto_markdown，人工补充写 manual_text，定稿导出用 final_markdown
CREATE TABLE IF NOT EXISTS report (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  period_start TEXT NOT NULL,
  period_end TEXT NOT NULL,
  auto_markdown TEXT NOT NULL DEFAULT '',
  manual_text TEXT NOT NULL DEFAULT '',
  final_markdown TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_report_kind_period ON report(kind, period_start);
CREATE INDEX IF NOT EXISTS idx_report_period ON report(period_start);
