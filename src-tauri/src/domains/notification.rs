//! 通知领域：对齐 旧版服务/notification.cjs。
//! 真实通知行（notification 表）+ 由日程/待办/快递/邮件派生的今日提醒（纯规则）。
use crate::db::{self, ApiError};
use crate::domains::notify_text as nt;
use rusqlite::Connection;
use serde_json::{json, Value};

const HOUR: i64 = 3_600_000;

fn setting_json(conn: &Connection, key: &str) -> Value {
    match db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[db::arg(Some(key.into()))]) {
        Ok(Some(row)) => {
            let raw = row.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string();
            serde_json::from_str::<Value>(&raw).ok().filter(|v| v.is_object()).unwrap_or(json!({}))
        }
        _ => json!({}),
    }
}

fn write_setting_json(conn: &Connection, key: &str, v: &Value) -> Result<(), ApiError> {
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)",
        &[db::arg(Some(key.into())), db::arg(Some(v.to_string()))],
    )?;
    Ok(())
}

fn local_offset(conn: &Connection) -> i64 {
    db::scalar_i64(
        conn,
        "SELECT CAST((julianday('now','localtime') - julianday('now')) * 86400000 AS INTEGER)",
        &[],
    )
    .unwrap_or(0)
}

fn rows(conn: &Connection, limit: i64) -> Result<Vec<Value>, ApiError> {
    let list = db::query(
        conn,
        "SELECT * FROM notification ORDER BY created_at DESC LIMIT ?",
        &[db::argi(Some(limit))],
    )?;
    Ok(list
        .into_iter()
        .map(|r| {
            json!({
                "id": r.get("id").cloned().unwrap_or(Value::Null),
                "module": r.get("module").cloned().unwrap_or(Value::Null),
                "level": r.get("level").cloned().unwrap_or(Value::Null),
                "title": r.get("title").cloned().unwrap_or(Value::Null),
                "body": r.get("body").cloned().unwrap_or(Value::Null),
                "at": r.get("createdAt").cloned().unwrap_or(Value::Null),
                "read": db::boolv(&r, "read").unwrap_or(false),
                "derived": false,
            })
        })
        .collect())
}

fn opt_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string())
}

/// 派生提醒：日程 / 逾期待办 / 待取件快递 / 未读重要邮件。
pub(crate) fn derived(conn: &Connection) -> Result<Vec<Value>, ApiError> {
    let t = db::now_ms();
    let off = local_offset(conn);
    let mut out: Vec<Value> = Vec::new();

    if let Ok(list) = db::query(
        conn,
        "SELECT id, title, start_at, remind_min, place FROM schedule WHERE start_at >= ? AND start_at <= ? ORDER BY start_at ASC LIMIT 5",
        &[db::argi(Some(t - HOUR)), db::argi(Some(t + 12 * HOUR))],
    ) {
        for s in list {
            let start_at = s.get("startAt").and_then(|v| v.as_i64()).unwrap_or(0);
            let remind_at = start_at - s.get("remindMin").and_then(|v| v.as_i64()).unwrap_or(0) * 60_000;
            let title = opt_str(&s, "title").unwrap_or_default();
            let place = opt_str(&s, "place");
            let copy = if t >= remind_at {
                nt::schedule_reminder(&title, start_at, place.as_deref(), t, off)
            } else {
                nt::schedule_today(&title, start_at, place.as_deref(), off)
            };
            out.push(json!({
                "id": format!("sch:{}", opt_str(&s, "id").unwrap_or_default()),
                "module": "schedule",
                "level": copy.level,
                "title": copy.title,
                "body": copy.body,
                "at": remind_at,
                "derived": true,
            }));
        }
    }

    if let Ok(list) = db::query(
        conn,
        "SELECT id, title, due_at FROM todo WHERE status IN ('未开始','进行中') AND due_at IS NOT NULL AND due_at < ? ORDER BY due_at ASC LIMIT 3",
        &[db::argi(Some(t))],
    ) {
        for x in list {
            let due_at = x.get("dueAt").and_then(|v| v.as_i64()).unwrap_or(0);
            let copy = nt::todo_due(&opt_str(&x, "title").unwrap_or_default(), due_at, t, off);
            out.push(json!({
                "id": format!("todo:{}", opt_str(&x, "id").unwrap_or_default()),
                "module": "todo",
                "level": copy.level,
                "title": copy.title,
                "body": copy.body,
                "at": due_at,
                "derived": true,
            }));
        }
    }

    // 待办：24 小时内到期（还没逾期）也提醒一次，别等到逾期才说话
    if let Ok(list) = db::query(
        conn,
        "SELECT id, title, due_at FROM todo WHERE status IN ('未开始','进行中') AND due_at IS NOT NULL \
           AND due_at >= ? AND due_at < ? ORDER BY due_at ASC LIMIT 3",
        &[db::argi(Some(t)), db::argi(Some(t + 24 * HOUR))],
    ) {
        for x in list {
            let due_at = x.get("dueAt").and_then(|v| v.as_i64()).unwrap_or(0);
            let copy = nt::todo_due(&opt_str(&x, "title").unwrap_or_default(), due_at, t, off);
            out.push(json!({
                "id": format!("todo-due:{}", opt_str(&x, "id").unwrap_or_default()),
                "module": "todo",
                "level": copy.level,
                "title": copy.title,
                "body": copy.body,
                "at": due_at,
                "derived": true,
            }));
        }
    }

    // 项目任务：逾期优先，其次是 24 小时内到期的（两者都按截止时间升序，最多各 3 条）
    if let Ok(list) = db::query(
        conn,
        "SELECT t.id, t.title, t.due_at, p.name AS project_name FROM project_task t \
         JOIN project p ON p.id = t.project_id \
         WHERE p.archived_at IS NULL AND t.status IN ('待办','进行中','已阻塞') \
           AND t.due_at IS NOT NULL AND t.due_at < ? \
         ORDER BY t.due_at ASC LIMIT 3",
        &[db::argi(Some(t))],
    ) {
        for x in list {
            let due_at = x.get("dueAt").and_then(|v| v.as_i64()).unwrap_or(0);
            let title = opt_str(&x, "title").unwrap_or_default();
            let project = opt_str(&x, "projectName").unwrap_or_default();
            let late = ((t - due_at) / HOUR).max(0);
            let (level, headline) = if late >= 24 {
                ("strong", format!("{} 已逾期 {} 天", title, late / 24))
            } else if late >= 1 {
                ("strong", format!("{} 已逾期 {} 小时", title, late))
            } else {
                ("normal", format!("{} 刚刚到期", title))
            };
            out.push(json!({
                "id": format!("pt:{}", opt_str(&x, "id").unwrap_or_default()),
                "module": "project",
                "level": level,
                "title": headline,
                "body": format!("{} · 原定 {}", project, format!("{} {}", nt::day_text(due_at, off), nt::clock(due_at, off))),
                "at": due_at,
                "derived": true,
            }));
        }
    }

    if let Ok(list) = db::query(
        conn,
        "SELECT t.id, t.title, t.due_at, p.name AS project_name FROM project_task t \
         JOIN project p ON p.id = t.project_id \
         WHERE p.archived_at IS NULL AND t.status IN ('待办','进行中','已阻塞') \
           AND t.due_at IS NOT NULL AND t.due_at >= ? AND t.due_at < ? \
         ORDER BY t.due_at ASC LIMIT 3",
        &[db::argi(Some(t)), db::argi(Some(t + 24 * HOUR))],
    ) {
        for x in list {
            let due_at = x.get("dueAt").and_then(|v| v.as_i64()).unwrap_or(0);
            let title = opt_str(&x, "title").unwrap_or_default();
            let project = opt_str(&x, "projectName").unwrap_or_default();
            let left = ((due_at - t) / HOUR).max(0);
            out.push(json!({
                "id": format!("pt-due:{}", opt_str(&x, "id").unwrap_or_default()),
                "module": "project",
                "level": "normal",
                "title": format!("{} 将在 {} 小时后到期", title, left.max(1)),
                "body": format!("{} · 截止 {}", project, format!("{} {}", nt::day_text(due_at, off), nt::clock(due_at, off))),
                "at": due_at,
                "derived": true,
            }));
        }
    }

    if let Ok(Some(m)) = db::query_one(
        conn,
        "SELECT COUNT(*) AS n, COALESCE(MAX(sent_at),0) AS latest FROM mail WHERE read = 0 AND important = 1",
        &[],
    ) {
        let n = m.get("n").and_then(|v| v.as_i64()).unwrap_or(0);
        let latest = m.get("latest").and_then(|v| v.as_i64()).unwrap_or(0);
        if n > 0 {
            let copy = nt::mail_digest(n, latest, t, off);
            out.push(json!({
                "id": "mail:important",
                "module": "mail",
                "level": copy.level,
                "title": copy.title,
                "body": copy.body,
                "at": if latest > 0 { latest } else { t - 60_000 },
                "derived": true,
            }));
        }
    }

    let read_map = setting_json(conn, "noticeDerivedRead");
    let dismissed = setting_json(conn, "noticeDismissed");
    Ok(out
        .into_iter()
        .filter(|i| {
            let id = i.get("id").and_then(|v| v.as_str()).unwrap_or("");
            !dismissed.get(id).map(|v| !v.is_null()).unwrap_or(false)
        })
        .map(|mut i| {
            let id = i.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let read = read_map.get(&id).map(|v| !v.is_null()).unwrap_or(false);
            i["read"] = json!(read);
            i
        })
        .collect())
}

fn ids_of(list: &[Value]) -> Vec<String> {
    list.iter()
        .map(|r| r.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string())
        .collect()
}

/// 真实行 + 派生提醒，同 id 前缀只保留一条，按时间倒序。
///
/// 这里统一按「通知 › 模块开关」过滤：关掉某个模块后，它既不再弹窗，
/// 也已经推过的历史行与规则派生条目都不再出现在通知中心、也不计入未读。
fn unified(conn: &Connection) -> Result<Vec<Value>, ApiError> {
    let real = rows(conn, 200)?;
    let real_ids = ids_of(&real);
    let mut merged = real;
    for d in derived(conn)? {
        let base = d.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let dup = real_ids.iter().any(|rid| *rid == base || rid.starts_with(&(base.clone() + ":")));
        if !dup {
            merged.push(d);
        }
    }
    // 设置只读一次：上面两个来源各自独立取数，逐条重读会把几十次同一条 app_setting 查询摊到每帧
    let cfg = crate::domains::notify::notify_config(conn);
    merged.retain(|i| {
        let m = i.get("module").and_then(|v| v.as_str()).unwrap_or("system");
        crate::domains::notify::module_allowed_with(&cfg, m)
    });
    merged.sort_by_key(|i| -(i.get("at").and_then(|v| v.as_i64()).unwrap_or(0)));
    Ok(merged)
}

fn today(conn: &Connection) -> Result<Vec<Value>, ApiError> {
    unified(conn)
}

fn unread_count(conn: &Connection) -> Result<i64, ApiError> {
    Ok(today(conn)?
        .iter()
        .filter(|i| !i.get("read").and_then(|v| v.as_bool()).unwrap_or(false))
        .count() as i64)
}

fn mark_all_read(conn: &Connection) -> Result<Value, ApiError> {
    db::with_tx(conn, |c| {
        let t = db::now_ms();
        db::exec(c, "UPDATE notification SET read = 1 WHERE read = 0", &[])?;
        let mut map = serde_json::Map::new();
        for i in derived(c)? {
            let id = i.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            map.insert(id, json!(t));
        }
        write_setting_json(c, "noticeDerivedRead", &Value::Object(map.clone()))?;
        db::exec(
            c,
            "INSERT INTO operation_log (action, detail, created_at) VALUES (?,?,?)",
            &[db::arg(Some("notification.readAll".into())), db::arg(Some(map.len().to_string())), db::argi(Some(t))],
        )?;
        Ok(json!(unread_count(c)?))
    })
}

fn create(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    db::with_tx(conn, |c| {
        let id = match dto.get("id").and_then(|v| v.as_str()) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => db::uid("ntf"),
        };
        let t = db::now_ms();
        db::exec(
            c,
            "INSERT OR REPLACE INTO notification (id,module,level,title,body,created_at,read) VALUES (?,?,?,?,?,?,?)",
            &[
                db::arg(Some(id.clone())),
                db::arg(Some(dto.get("module").and_then(|v| v.as_str()).unwrap_or("system").to_string())),
                db::arg(Some(dto.get("level").and_then(|v| v.as_str()).unwrap_or("normal").to_string())),
                db::arg(Some(dto.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string())),
                match dto.get("body") {
                    Some(Value::String(s)) => db::arg(Some(s.clone())),
                    _ => Value::Null,
                },
                db::argi(Some(t)),
                db::argi(Some(0)),
            ],
        )?;
        Ok(json!(id))
    })
}

/// 后台任务（天气播报等）写应用内通知的唯一入口：与用户手动创建共用同一张表，
/// 前端通知中心照常展示、计数、标记已读。
pub fn push_system(conn: &Connection, module: &str, title: &str, body: &str, level: &str) -> Result<String, ApiError> {
    push_system_id(conn, "", module, title, body, level)
}

/// 同上，但允许调用方指定落库 id。
///
/// 提醒调度器把派生条目的 id（如 `todo-due:todo_xxx`）原样带进来，这样
/// `unified()` 会把「已推送的真实行」与「仍然活着的派生条目」按 id 判成同一条，
/// 通知中心只显示一次，而不是推一条、旁边再挂一条一模一样的派生项。
pub fn push_system_id(
    conn: &Connection,
    id: &str,
    module: &str,
    title: &str,
    body: &str,
    level: &str,
) -> Result<String, ApiError> {
    let mut dto = json!({ "module": module, "title": title, "body": body, "level": level });
    if !id.is_empty() {
        dto["id"] = json!(id);
    }
    let v = create(conn, &dto)?;
    Ok(v.as_str().unwrap_or_default().to_string())
}

fn remove(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_str(p, "id").or_else(|| p.as_str().map(|s| s.to_string())).unwrap_or_default();
    db::with_tx(conn, |c| {
        db::exec(c, "DELETE FROM notification WHERE id = ?", &[db::arg(Some(id.clone()))])?;
        Ok(json!(true))
    })
}

fn list(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let module = opt_str(p, "module").unwrap_or_default();
    let limit = p.get("limit").and_then(|v| v.as_i64()).unwrap_or(60).clamp(1, 200);
    let offset = p.get("offset").and_then(|v| v.as_i64()).unwrap_or(0).max(0);
    let only_unread = p.get("onlyUnread").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut all = unified(conn)?;
    if !module.is_empty() {
        all.retain(|i| i.get("module").and_then(|v| v.as_str()) == Some(module.as_str()));
    }
    if only_unread {
        all.retain(|i| !i.get("read").and_then(|v| v.as_bool()).unwrap_or(false));
    }
    let total = all.len() as i64;
    let items: Vec<Value> = all.into_iter().skip(offset as usize).take(limit as usize).collect();
    Ok(json!({
        "items": items,
        "total": total,
        "offset": offset,
        "limit": limit,
        "hasMore": offset + limit < total,
    }))
}

pub(crate) fn counts(conn: &Connection) -> Result<Value, ApiError> {
    let all = unified(conn)?;
    let mut by_module = serde_json::Map::new();
    let mut unread = 0i64;
    for i in &all {
        let m = i.get("module").and_then(|v| v.as_str()).unwrap_or("system").to_string();
        let n = by_module.get(&m).and_then(|v| v.as_i64()).unwrap_or(0);
        by_module.insert(m, json!(n + 1));
        if !i.get("read").and_then(|v| v.as_bool()).unwrap_or(false) {
            unread += 1;
        }
    }
    Ok(json!({ "total": all.len() as i64, "unread": unread, "byModule": Value::Object(by_module) }))
}

fn mark_read(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let key = opt_str(p, "id").or_else(|| p.as_str().map(|s| s.to_string())).unwrap_or_default();
    if key.is_empty() {
        return Ok(json!(false));
    }
    db::with_tx(conn, |c| {
        if db::query_one(c, "SELECT id FROM notification WHERE id = ?", &[db::arg(Some(key.clone()))])?.is_some() {
            let n = db::exec(c, "UPDATE notification SET read = 1 WHERE id = ?", &[db::arg(Some(key.clone()))])?;
            return Ok(json!(n > 0));
        }
        let exists = derived(c)?.iter().any(|i| i.get("id").and_then(|v| v.as_str()) == Some(key.as_str()));
        if !exists {
            return Ok(json!(false));
        }
        let mut map = setting_json(c, "noticeDerivedRead");
        map[&key] = json!(db::now_ms());
        write_setting_json(c, "noticeDerivedRead", &map)?;
        Ok(json!(true))
    })
}

fn clear_read(conn: &Connection) -> Result<Value, ApiError> {
    db::with_tx(conn, |c| {
        let t = db::now_ms();
        let current = derived(c)?;
        let read_derived: Vec<String> = current
            .iter()
            .filter(|i| i.get("read").and_then(|v| v.as_bool()).unwrap_or(false))
            .map(|i| i.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string())
            .collect();
        let changes = db::exec(c, "DELETE FROM notification WHERE read = 1", &[])? as i64;
        let mut dismissed = setting_json(c, "noticeDismissed");
        for id in &read_derived {
            dismissed[id] = json!(t);
        }
        let mut alive = serde_json::Map::new();
        for i in &current {
            let id = i.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(v) = dismissed.get(&id) {
                if !v.is_null() {
                    alive.insert(id, v.clone());
                }
            }
        }
        write_setting_json(c, "noticeDismissed", &Value::Object(alive))?;
        db::exec(c, "DELETE FROM app_setting WHERE key = 'noticeDerivedRead'", &[])?;
        db::exec(
            c,
            "INSERT INTO operation_log (action, detail, created_at) VALUES (?,?,?)",
            &[
                db::arg(Some("notification.clearRead".into())),
                db::arg(Some(format!("{}+{}", changes, read_derived.len()))),
                db::argi(Some(t)),
            ],
        )?;
        Ok(json!(changes + read_derived.len() as i64))
    })
}

fn detail(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let key = opt_str(p, "id").or_else(|| p.as_str().map(|s| s.to_string())).unwrap_or_default();
    if key.is_empty() {
        return Ok(Value::Null);
    }
    Ok(unified(conn)?
        .into_iter()
        .find(|i| i.get("id").and_then(|v| v.as_str()) == Some(key.as_str()))
        .unwrap_or(Value::Null))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "today" => Ok(Value::Array(today(conn)?)),
        "unreadCount" => Ok(json!(unread_count(conn)?)),
        "markAllRead" => mark_all_read(conn),
        "create" => create(conn, p),
        "remove" => remove(conn, p),
        "list" => list(conn, p),
        "counts" => counts(conn),
        "markRead" => mark_read(conn, p),
        "clearRead" => clear_read(conn),
        "get" => detail(conn, p),
        other => Err(ApiError::not_migrated(&format!("notification:{}", other))),
    }
}

/// 带 AppHandle 的入口：test / push 要出浮层与系统 toast，得走事件推送引擎。
pub fn handle_with(
    app: &tauri::AppHandle,
    conn: &Connection,
    method: &str,
    p: &Value,
) -> Result<Value, ApiError> {
    match method {
        // 自检：强制推一条，跳过去重与模块开关，让设置页能立刻看到两条通道的结果。
        "test" => crate::domains::notify::push(
            Some(app),
            conn,
            &json!({
                "module": "system",
                "title": "测试通知",
                "body": "这是一条来自「几件事」的测试通知",
                "level": "normal",
                "force": true,
            }),
        ),
        "push" => crate::domains::notify::push(Some(app), conn, p),
        other => handle(conn, other, p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (std::path::PathBuf, Connection) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("tk-notice-{}", db::uid("t")));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let (conn, _applied) = db::open(&dir.join("toolkit.db")).expect("开临时库");
        (dir, conn)
    }

    fn set_notify(conn: &Connection, cfg: Value) {
        conn.execute(
            "INSERT OR REPLACE INTO app_setting (key,value) VALUES ('notify', ?)",
            rusqlite::params![cfg.to_string()],
        )
        .unwrap();
    }

    /// 关掉「通知 › 天气」：已经推过的天气行也不该再出现在通知中心、不计数、不计未读。
    #[test]
    fn module_off_hides_pushed_rows_and_unread() {
        let (dir, conn) = temp_db();
        for (id, module) in [("n1", "weather"), ("n2", "todo")] {
            conn.execute(
                "INSERT INTO notification (id,module,level,title,body,created_at,read) VALUES (?,?,?,?,?,?,0)",
                rusqlite::params![id, module, "normal", "标题", "正文", db::now_ms()],
            )
            .unwrap();
        }

        let all = unified(&conn).unwrap();
        assert_eq!(all.len(), 2, "两个模块都开着时都在");
        assert_eq!(counts(&conn).unwrap().get("unread").and_then(|v| v.as_i64()), Some(2));

        set_notify(&conn, json!({ "weather": false }));

        let all = unified(&conn).unwrap();
        assert_eq!(all.len(), 1, "天气关掉后只剩待办：{:?}", all);
        assert!(all.iter().all(|i| i.get("module").and_then(|v| v.as_str()) != Some("weather")));
        let c = counts(&conn).unwrap();
        assert_eq!(c.get("unread").and_then(|v| v.as_i64()), Some(1), "未读数同步减少");
        assert!(c.get("byModule").and_then(|v| v.get("weather")).is_none(), "按模块统计里没有天气");

        // 列表接口也走同一处过滤
        let listed = list(&conn, &json!({})).unwrap();
        assert_eq!(listed.get("total").and_then(|v| v.as_i64()), Some(1));
        // 显式按天气筛也一样是空
        let weather = list(&conn, &json!({ "module": "weather" })).unwrap();
        assert_eq!(weather.get("total").and_then(|v| v.as_i64()), Some(0));

        // system 没有开关位，永远放行
        conn.execute(
            "INSERT INTO notification (id,module,level,title,body,created_at,read) VALUES ('n3','system','normal','测试','',?,0)",
            rusqlite::params![db::now_ms()],
        )
        .unwrap();
        assert!(unified(&conn).unwrap().iter().any(|i| i.get("id").and_then(|v| v.as_str()) == Some("n3")));

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
