// 待办领域：SQL 与业务规则对齐 electron/services/todo.cjs。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

/// 优先级 = 四象限（重要 × 紧急），按「紧急且重要 → 重要不紧急 → 紧急不重要 → 不紧急不重要」排序。
/// 项目任务与待办共用这套取值：两表靠 sync_from_todo / sync_from_task 原样镜像这一列。
pub(crate) const QUADRANTS: [&str; 4] = ["紧急且重要", "重要不紧急", "紧急不重要", "不紧急不重要"];
pub(crate) const DEFAULT_PRIORITY: &str = "重要不紧急";

/// 把旧口径（高/中/低）、空值与新四象限值统一归一化；陌生值返回 None，由调用方报 PRIORITY_INVALID。
/// 保留旧值兼容是为了不让 MCP 计划条与旧脚本在升级后一次性失效。
pub(crate) fn normalize_priority(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "" => Some(DEFAULT_PRIORITY),
        "高" => Some("紧急且重要"),
        "中" => Some("重要不紧急"),
        "低" => Some("不紧急不重要"),
        other => QUADRANTS.iter().copied().find(|q| *q == other),
    }
}

fn bad_priority(raw: &str) -> ApiError {
    ApiError::new(
        "PRIORITY_INVALID",
        format!("priority 只能是 紧急且重要 / 重要不紧急 / 紧急不重要 / 不紧急不重要：{}", raw),
    )
}

fn parse_labels(v: &Value) -> Value {
    match v.as_str() {
        Some(s) if !s.is_empty() => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => Value::Array(a),
            _ => json!([]),
        },
        _ => json!([]),
    }
}

fn serialize_labels(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::Array(a) => {
            if a.is_empty() {
                Value::Null
            } else {
                Value::String(serde_json::to_string(a).unwrap_or_default())
            }
        }
        Value::String(s) => Value::String(s.clone()),
        other => Value::String(other.to_string()),
    }
}

fn default_list(conn: &Connection) -> Result<Option<Value>, ApiError> {
    if let Some(row) = db::query_one(
        conn,
        "SELECT * FROM todo_list WHERE deleted_at IS NULL AND is_default = 1 ORDER BY sort ASC LIMIT 1",
        &[],
    )? {
        return Ok(Some(row));
    }
    Ok(db::query_one(
        conn,
        "SELECT * FROM todo_list WHERE deleted_at IS NULL ORDER BY sort ASC LIMIT 1",
        &[],
    )?)
}

fn get_one(conn: &Connection, id: &str) -> Result<Value, ApiError> {
    let Some(mut row) = db::query_one(conn, "SELECT * FROM todo WHERE id = ?", &[json!(id)])? else {
        return Ok(Value::Null);
    };
    let subs = db::query(conn, "SELECT * FROM todo_subtask WHERE todo_id = ? ORDER BY sort ASC", &[json!(id)])?;
    if let Some(obj) = row.as_object_mut() {
        let labels = parse_labels(obj.get("labels").unwrap_or(&Value::Null));
        obj.insert("labels".into(), labels);
        obj.insert("subtasks".into(), Value::Array(subs));
    }
    Ok(row)
}

fn list(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let mut where_: Vec<String> = vec!["1=1".into()];
    let mut args: Vec<Value> = Vec::new();
    if let Some(s) = db::s(p, "status") {
        where_.push("t.status = ?".into());
        args.push(json!(s));
    }
    if let Some(s) = db::s(p, "listId") {
        where_.push("t.list_id = ?".into());
        args.push(json!(s));
    }
    if let Some(s) = db::s(p, "priority") {
        // 过滤条件也接受旧口径，避免旧调用方传「高」时静默查出空列表
        if let Some(q) = normalize_priority(&s) {
            where_.push("t.priority = ?".into());
            args.push(json!(q));
        }
    }
    if db::boolv(p, "onlyPending").unwrap_or(false) {
        where_.push("t.status IN ('未开始','进行中')".into());
    }
    let sql = format!(
        "SELECT t.*, l.name AS list_name FROM todo t LEFT JOIN todo_list l ON l.id = t.list_id WHERE {} ORDER BY t.sort ASC, t.created_at DESC",
        where_.join(" AND ")
    );
    let mut rows = db::query(conn, &sql, &args)?;
    if rows.is_empty() {
        return Ok(json!([]));
    }
    let ids: Vec<Value> = rows.iter().filter_map(|r| r.get("id").cloned()).collect();
    let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let subs = db::query(
        conn,
        &format!("SELECT * FROM todo_subtask WHERE todo_id IN ({}) ORDER BY sort ASC", marks),
        &ids,
    )?;
    let mut by_todo: std::collections::HashMap<String, Vec<Value>> = std::collections::HashMap::new();
    for s in subs {
        if let Some(tid) = s.get("todoId").and_then(|v| v.as_str()) {
            by_todo.entry(tid.to_string()).or_default().push(s);
        }
    }
    for r in rows.iter_mut() {
        let id = r.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let labels = parse_labels(r.get("labels").unwrap_or(&Value::Null));
        let sub_rows = by_todo.get(&id).cloned().unwrap_or_default();
        if let Some(obj) = r.as_object_mut() {
            obj.insert("labels".into(), labels);
            obj.insert("subtasks".into(), json!(sub_rows));
        }
    }
    Ok(Value::Array(rows))
}

pub(crate) fn find_list_by_name(conn: &Connection, name: &str) -> Result<Option<Value>, ApiError> {
    let n = name.trim();
    if n.is_empty() {
        return Ok(None);
    }
    Ok(db::query_one(
        conn,
        "SELECT * FROM todo_list WHERE deleted_at IS NULL AND lower(name) = lower(?)",
        &[json!(n)],
    )?)
}

pub(crate) fn create_list_raw(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let name = db::s(p, "name").unwrap_or_default();
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::invalid("清单名不能为空"));
    }
    if let Some(existed) = find_list_by_name(conn, &name)? {
        return Ok(existed);
    }
    let id = db::uid("list");
    let max = db::scalar_i64(conn, "SELECT COALESCE(MAX(sort),-1) FROM todo_list", &[])?;
    db::exec(
        conn,
        "INSERT INTO todo_list (id,name,color,sort) VALUES (?,?,?,?)",
        &[json!(id), json!(name), db::arg(db::s(p, "color")), json!(max + 1)],
    )?;
    Ok(db::query_one(conn, "SELECT * FROM todo_list WHERE id = ?", &[json!(id)])?.unwrap_or(Value::Null))
}

pub(crate) fn create_raw(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let title = db::s(p, "title").ok_or_else(|| ApiError::invalid("title 必填"))?;
    if title.trim().is_empty() {
        return Err(ApiError::invalid("title 不能为空"));
    }
    let id = db::uid("todo");
    let t = db::now_ms();
    let list_id = match db::s(p, "listId") {
        Some(v) => Some(v),
        None => default_list(conn)?.and_then(|f| f.get("id").and_then(|v| v.as_str()).map(|s| s.to_string())),
    };
    let labels = serialize_labels(p.get("labels").unwrap_or(&Value::Null));
    let priority = match db::s(p, "priority") {
        Some(raw) => normalize_priority(&raw).ok_or_else(|| bad_priority(&raw))?,
        None => DEFAULT_PRIORITY,
    };
    db::exec(
        conn,
        "INSERT INTO todo (id,title,note,list_id,priority,due_at,remind_at,status,recur_rule,source_type,source_ref,labels,schedule_id,sort,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        &[
            json!(id),
            json!(title),
            db::arg(db::s(p, "note")),
            db::arg(list_id),
            json!(priority),
            db::argi(db::i64v(p, "dueAt")),
            db::argi(db::i64v(p, "remindAt")),
            json!(db::s(p, "status").unwrap_or_else(|| "未开始".into())),
            db::arg(db::s(p, "recurRule")),
            db::arg(db::s(p, "sourceType")),
            db::arg(db::s(p, "sourceRef")),
            labels,
            db::arg(db::s(p, "scheduleId")),
            json!(db::i64v(p, "sort").unwrap_or(0)),
            json!(t),
            json!(t),
        ],
    )?;
    if let Some(Value::Array(subs)) = p.get("subtasks") {
        for (i, s) in subs.iter().enumerate() {
            let sub_id = db::uid("sub");
            db::exec(
                conn,
                "INSERT INTO todo_subtask (id,todo_id,title,done,sort) VALUES (?,?,?,?,?)",
                &[
                    json!(sub_id),
                    json!(id),
                    json!(s.get("title").and_then(|v| v.as_str()).unwrap_or_default()),
                    json!(if db::boolv(s, "done").unwrap_or(false) { 1 } else { 0 }),
                    json!(i as i64),
                ],
            )?;
        }
    }
    let row = get_one(conn, &id)?;
    // 已和项目任务关联的待办（转待办时创建）要把标题/状态同步过去。
    crate::domains::project::sync_from_todo(conn, &id)?;
    Ok(row)
}

const FIELD_MAP: &[(&str, &str)] = &[
    ("title", "title"),
    ("note", "note"),
    ("listId", "list_id"),
    ("dueAt", "due_at"),
    ("remindAt", "remind_at"),
    ("status", "status"),
    ("recurRule", "recur_rule"),
    ("sort", "sort"),
    ("focusSeconds", "focus_seconds"),
    ("scheduleId", "schedule_id"),
];

pub(crate) fn update_raw(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
    let cur = db::query_one(conn, "SELECT * FROM todo WHERE id = ?", &[json!(id)])?
        .ok_or_else(|| ApiError::new("TODO_NOT_FOUND", "待办不存在"))?;
    // 标题不能改成空白：空串会让列表里出现一条点不中的行。
    if let Some(t) = db::s(p, "title") {
        if t.trim().is_empty() {
            return Err(ApiError::invalid("title 不能为空"));
        }
    }
    let mut fields: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    for (k, col) in FIELD_MAP {
        if let Some(v) = p.get(*k) {
            fields.push(format!("{} = ?", col));
            args.push(v.clone());
        }
    }
    // 优先级单独处理：四象限取值 + 旧口径归一化，非法值直接报错而不是原样落库
    if let Some(raw) = db::s(p, "priority") {
        let q = normalize_priority(&raw).ok_or_else(|| bad_priority(&raw))?;
        fields.push("priority = ?".into());
        args.push(json!(q));
    }
    if let Some(v) = p.get("labels") {
        fields.push("labels = ?".into());
        args.push(serialize_labels(v));
    }
    let status = db::s(p, "status");
    if status.as_deref() == Some("已完成") && cur.get("doneAt").map(|v| v.is_null()).unwrap_or(true) {
        fields.push("done_at = ?".into());
        args.push(json!(db::now_ms()));
    }
    if let Some(s) = &status {
        if s != "已完成" {
            fields.push("done_at = NULL".into());
        }
    }
    if fields.is_empty() {
        return get_one(conn, &id);
    }
    fields.push("updated_at = ?".into());
    args.push(json!(db::now_ms()));
    args.push(json!(id));
    db::exec(conn, &format!("UPDATE todo SET {} WHERE id = ?", fields.join(", ")), &args)?;
    crate::domains::project::sync_from_todo(conn, &id)?;
    get_one(conn, &id)
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "list" => list(conn, p),
        "lists" => Ok(Value::Array(db::query(
            conn,
            "SELECT * FROM todo_list WHERE deleted_at IS NULL ORDER BY sort ASC",
            &[],
        )?)),
        "createList" => db::with_tx(conn, |tx| create_list_raw(tx, p)),
        "updateList" => db::with_tx(conn, |tx| {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            let name = db::s(p, "name").unwrap_or_default().trim().to_string();
            if name.is_empty() {
                return Err(ApiError::invalid("清单名不能为空"));
            }
            if db::query_one(conn, "SELECT id FROM todo_list WHERE id = ?", &[json!(id)])?.is_none() {
                return Err(ApiError::new("LIST_NOT_FOUND", "清单不存在"));
            }
            if db::query_one(
                conn,
                "SELECT id FROM todo_list WHERE deleted_at IS NULL AND lower(name) = lower(?) AND id <> ?",
                &[json!(name), json!(id)],
            )?
            .is_some()
            {
                return Err(ApiError::new("LIST_NAME_EXISTS", "已有同名清单"));
            }
            db::exec(tx, "UPDATE todo_list SET name = ? WHERE id = ?", &[json!(name), json!(id)])?;
            Ok(db::query_one(tx, "SELECT * FROM todo_list WHERE id = ?", &[json!(id)])?.unwrap_or(Value::Null))
        }),
        "removeList" => db::with_tx(conn, |tx| {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            let row = db::query_one(tx, "SELECT * FROM todo_list WHERE id = ?", &[json!(id)])?
                .ok_or_else(|| ApiError::new("LIST_NOT_FOUND", "清单不存在"))?;
            if db::boolv(&row, "isDefault").unwrap_or(false) {
                return Err(ApiError::new("LIST_IS_DEFAULT", "默认清单不能删除"));
            }
            let fallback = default_list(tx)?.ok_or_else(|| ApiError::new("LIST_DEFAULT_MISSING", "缺少默认清单"))?;
            let fb_id = fallback.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let moved = db::scalar_i64(tx, "SELECT COUNT(*) FROM todo WHERE list_id = ?", &[json!(id)])?;
            db::exec(tx, "UPDATE todo SET list_id = ? WHERE list_id = ?", &[json!(fb_id), json!(id)])?;
            db::exec(tx, "DELETE FROM todo_list WHERE id = ?", &[json!(id)])?;
            Ok(json!({ "list": row, "count": moved, "defaultList": fallback }))
        }),
        "get" => {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            get_one(conn, &id)
        }
        "create" => db::with_tx(conn, |tx| create_raw(tx, p)),
        "update" => {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            let prev = if p.get("status").is_some() {
                db::query_one(conn, "SELECT status FROM todo WHERE id = ?", &[json!(id)])?
            } else {
                None
            };
            let row = db::with_tx(conn, |tx| update_raw(tx, p))?;
            let became_done = row.get("status").and_then(|v| v.as_str()) == Some("已完成")
                && prev.and_then(|r| r.get("status").and_then(|v| v.as_str()).map(|s| s != "已完成")).unwrap_or(true);
            if became_done {
                let _ = close_pomodoro_for_task(conn, &id);
            }
            Ok(row)
        }
        "toggle" => {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            let row = db::with_tx(conn, |tx| {
                let cur = db::query_one(tx, "SELECT status FROM todo WHERE id = ?", &[json!(id)])?
                    .ok_or_else(|| ApiError::new("TODO_NOT_FOUND", "待办不存在"))?;
                let cur_status = cur.get("status").and_then(|v| v.as_str()).unwrap_or("未开始");
                let next = if cur_status == "已完成" { "未开始" } else { "已完成" };
                update_raw(tx, &json!({ "id": id, "status": next }))
            })?;
            if row.get("status").and_then(|v| v.as_str()) == Some("已完成") {
                let _ = close_pomodoro_for_task(conn, &id);
            }
            Ok(row)
        }
        "remove" => {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            db::with_tx(conn, |tx| {
                db::exec(tx, "DELETE FROM todo WHERE id = ?", &[json!(id)])?;
                Ok(json!(true))
            })?;
            let _ = close_pomodoro_for_task(conn, &id);
            Ok(json!(true))
        }
        // 批量删除：一次事务删完，返回实际删掉的条数；项目任务的 todo_id 由外键 ON DELETE SET NULL 自动解除
        "removeMany" => {
            let ids: Vec<String> = match p.get("ids") {
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .filter(|s| !s.is_empty())
                    .collect(),
                _ => Vec::new(),
            };
            if ids.is_empty() {
                return Err(ApiError::invalid("请选择要删除的待办"));
            }
            let n = db::with_tx(conn, |tx| {
                let mut n: i64 = 0;
                for id in &ids {
                    n += db::exec(tx, "DELETE FROM todo WHERE id = ?", &[json!(id)])? as i64;
                }
                Ok(n)
            })?;
            for id in &ids {
                let _ = close_pomodoro_for_task(conn, id);
            }
            Ok(json!({ "count": n }))
        }
        "reorder" => {
            let ids = p.get("ids").cloned().unwrap_or(json!([]));
            db::with_tx(conn, |tx| {
                if let Value::Array(arr) = ids {
                    for (i, id) in arr.iter().enumerate() {
                        db::exec(tx, "UPDATE todo SET sort = ? WHERE id = ?", &[json!(i as i64), id.clone()])?;
                    }
                }
                Ok(json!(true))
            })
        }
        "addSubtask" => {
            let todo_id = db::s(p, "todoId").ok_or_else(|| ApiError::invalid("todoId 必填"))?;
            let title = db::s(p, "title").ok_or_else(|| ApiError::invalid("title 必填"))?;
            db::with_tx(conn, |tx| {
                let id = db::uid("sub");
                let max = db::scalar_i64(tx, "SELECT COALESCE(MAX(sort),-1) FROM todo_subtask WHERE todo_id = ?", &[json!(todo_id)])?;
                db::exec(
                    tx,
                    "INSERT INTO todo_subtask (id,todo_id,title,done,sort) VALUES (?,?,?,?,?)",
                    &[json!(id), json!(todo_id), json!(title), json!(0), json!(max + 1)],
                )?;
                get_one(tx, &todo_id)
            })
        }
        "toggleSubtask" => {
            let id = db::s(p, "id").ok_or_else(|| ApiError::invalid("id 必填"))?;
            db::with_tx(conn, |tx| {
                let row = db::query_one(tx, "SELECT * FROM todo_subtask WHERE id = ?", &[json!(id)])?
                    .ok_or_else(|| ApiError::new("SUBTASK_NOT_FOUND", "子任务不存在"))?;
                let done = db::boolv(&row, "done").unwrap_or(false);
                db::exec(tx, "UPDATE todo_subtask SET done = ? WHERE id = ?", &[json!(if done { 0 } else { 1 }), json!(id)])?;
                let todo_id = row.get("todoId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
                get_one(tx, &todo_id)
            })
        }
        "stats" => {
            let pending = db::scalar_i64(conn, "SELECT COUNT(*) FROM todo WHERE status IN ('未开始','进行中')", &[])?;
            let done = db::scalar_i64(conn, "SELECT COUNT(*) FROM todo WHERE status = '已完成'", &[])?;
            let overdue = db::scalar_i64(
                conn,
                "SELECT COUNT(*) FROM todo WHERE status IN ('未开始','进行中') AND due_at IS NOT NULL AND due_at < ?",
                &[json!(db::now_ms())],
            )?;
            let focus = db::scalar_i64(conn, "SELECT COALESCE(SUM(focus_seconds),0) FROM todo", &[])?;
            Ok(json!({ "pending": pending, "done": done, "overdue": overdue, "focusSeconds": focus }))
        }
        other => Err(ApiError::not_migrated(&format!("todo:{}", other))),
    }
}

/// 绑定的待办结束后顺手收尾番茄钟；失败不影响待办本身。
pub(crate) fn close_pomodoro_for_task(conn: &Connection, task_id: &str) -> Result<(), ApiError> {
    db::exec(
        conn,
        "UPDATE pomodoro_session SET status = '已完成', ended_at = ? WHERE task_id = ? AND ended_at IS NULL",
        &[json!(db::now_ms()), json!(task_id)],
    )?;
    Ok(())
}
