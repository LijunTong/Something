-- 项目与项目任务（对齐 WorkStation 的 projects/tasks），并把已有的 project_plan 迁成项目。
-- 注意：不碰 todo / todo_list，待办页数据与计数完全不变。
-- 时间一律毫秒时间戳；状态枚举在 Rust 侧校验（SQLite 不能给已有列补 CHECK）。

CREATE TABLE IF NOT EXISTS project (
  id              TEXT PRIMARY KEY,
  name            TEXT NOT NULL,
  description     TEXT NOT NULL DEFAULT '',
  status          TEXT NOT NULL DEFAULT '规划中',
  priority        TEXT NOT NULL DEFAULT '中',
  color           TEXT,
  progress_mode   TEXT NOT NULL DEFAULT 'auto',
  progress_manual INTEGER CHECK (progress_manual IS NULL OR (progress_manual >= 0 AND progress_manual <= 100)),
  start_date      INTEGER,
  due_date        INTEGER,
  repo_path       TEXT,
  sort            INTEGER NOT NULL DEFAULT 0,
  archived_at     INTEGER,
  created_at      INTEGER NOT NULL,
  updated_at      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS project_task (
  id             TEXT PRIMARY KEY,
  project_id     TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
  title          TEXT NOT NULL,
  notes          TEXT NOT NULL DEFAULT '',
  status         TEXT NOT NULL DEFAULT '待办',
  priority       TEXT NOT NULL DEFAULT '中',
  due_at         INTEGER,
  remind_before  INTEGER NOT NULL DEFAULT 0,
  estimate_min   INTEGER,
  spent_min      INTEGER,
  blocked_reason TEXT,
  todo_id        TEXT UNIQUE REFERENCES todo(id) ON DELETE SET NULL,
  schedule_id    TEXT REFERENCES schedule(id) ON DELETE SET NULL,
  sort           INTEGER NOT NULL DEFAULT 0,
  started_at     INTEGER,
  completed_at   INTEGER,
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_project_archived      ON project(archived_at, sort);
CREATE INDEX IF NOT EXISTS idx_project_task_project  ON project_task(project_id, status);
CREATE INDEX IF NOT EXISTS idx_project_task_due      ON project_task(due_at);
CREATE INDEX IF NOT EXISTS idx_project_task_todo     ON project_task(todo_id);
CREATE INDEX IF NOT EXISTS idx_todo_source           ON todo(source_type, source_ref);

-- project_plan 保留给 MCP 按 project_key 反查，补一列指向真正的项目行。
ALTER TABLE project_plan ADD COLUMN project_id TEXT;

-- 1) 每条计划 → 一个项目（id 用 project_key，保证 MCP 的 key 仍然指向同一个项目）
INSERT OR IGNORE INTO project (id, name, description, status, priority, progress_mode, repo_path, sort, created_at, updated_at)
SELECT
  p.project_key,
  COALESCE(NULLIF(p.title, ''), l.name, '项目'),
  COALESCE(p.summary, ''),
  '进行中',
  '中',
  'auto',
  p.repo_path,
  0,
  COALESCE(p.created_at, CAST(strftime('%s','now') AS INTEGER) * 1000),
  COALESCE(p.updated_at, CAST(strftime('%s','now') AS INTEGER) * 1000)
FROM project_plan p
LEFT JOIN todo_list l ON l.id = p.list_id;

UPDATE project_plan SET project_id = project_key WHERE project_id IS NULL;

-- 2) 计划条目（todo.source_type='plan'）→ 项目任务，并登记 todo_id（视为已「转为待办」，不删原待办）
INSERT OR IGNORE INTO project_task (id, project_id, title, notes, status, priority, due_at, todo_id, sort, started_at, completed_at, created_at, updated_at)
SELECT
  'pt_' || t.id,
  p.project_id,
  t.title,
  COALESCE(t.note, ''),
  CASE t.status WHEN '进行中' THEN '进行中' WHEN '已完成' THEN '已完成' ELSE '待办' END,
  COALESCE(t.priority, '中'),
  t.due_at,
  t.id,
  COALESCE(t.sort, 0),
  NULL,
  t.done_at,
  COALESCE(t.created_at, CAST(strftime('%s','now') AS INTEGER) * 1000),
  COALESCE(t.updated_at, t.created_at, CAST(strftime('%s','now') AS INTEGER) * 1000)
FROM todo t
JOIN project_plan p ON p.list_id = t.list_id
WHERE t.source_type = 'plan' AND p.project_id IS NOT NULL;
