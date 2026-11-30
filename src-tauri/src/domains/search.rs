//! 全局搜索：跨模块 LIKE 查询（对齐 electron/services/search.cjs，只读不写库）。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

const LIMIT: i64 = 6;

/// 转义 LIKE 通配符，避免用户输入 % 或 _ 造成全表命中。
fn like_of(keyword: &str) -> String {
    let mut out = String::from("%");
    for ch in keyword.chars() {
        if ch == '\\' || ch == '%' || ch == '_' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

fn str_of(row: &Value, key: &str) -> String {
    row.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn int_of(row: &Value, key: &str) -> Option<i64> {
    row.get(key).and_then(|v| v.as_i64())
}

/// 用「 · 」拼接非空片段，与 Electron 版的 meta 拼接一致。
fn join_meta(parts: &[String]) -> String {
    parts.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ")
}

/// 去掉 HTML 标签与多余空白，把正文压成一行纯文本（用于搜索结果里的命中片段）。
fn plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    let mut last_space = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                last_space = false;
            }
            _ if in_tag => {}
            _ if ch.is_whitespace() => {
                if !last_space {
                    out.push(' ');
                    last_space = true;
                }
            }
            _ => {
                out.push(ch);
                last_space = false;
            }
        }
    }
    out.trim().to_string()
}

/// 从摘要/正文里裁出命中词附近的一段，让用户能看见「为什么这条被搜到」。
/// 返回 None 表示标题已经命中，不需要额外片段。
fn snippet_of(fields: &[String], keyword: &str) -> Option<String> {
    let needle = keyword.to_lowercase();
    if needle.is_empty() {
        return None;
    }
    for raw in fields {
        if raw.trim().is_empty() {
            continue;
        }
        let plain = plain_text(raw);
        let lower = plain.to_lowercase();
        let pos = match lower.find(&needle) {
            Some(p) => p,
            None => continue,
        };
        let chars: Vec<char> = plain.chars().collect();
        let hit_at = lower[..pos].chars().count();
        let hit_len = needle.chars().count();
        let start = hit_at.saturating_sub(20);
        let end = (hit_at + hit_len + 40).min(chars.len());
        let body: String = chars[start..end].iter().collect();
        let mut text = String::new();
        if start > 0 {
            text.push('…');
        }
        text.push_str(body.trim());
        if end < chars.len() {
            text.push('…');
        }
        return Some(text);
    }
    None
}

/// 毫秒时间戳 → `M/D HH:mm`（按 UTC+8 显示，不引 chrono）。
fn clock(ts: i64) -> String {
    let secs = ts / 1000 + 8 * 3600;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Howard Hinnant 的 civil_from_days：自 1970-01-01 起的天数 → (月,日)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let _ = era;
    format!("{}/{} {:02}:{:02}", m, d, rem / 3600, (rem % 3600) / 60)
}

fn query(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let keyword = p.get("keyword").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if keyword.is_empty() {
        return Ok(json!({ "keyword": "", "total": 0, "groups": [] }));
    }
    let like = like_of(&keyword);
    let arg = || db::arg(Some(like.clone()));
    let mut groups: Vec<Value> = Vec::new();

    let todos = db::query(
        conn,
        "SELECT id, title, status, due_at FROM todo WHERE title LIKE ? ESCAPE '\\' ORDER BY updated_at DESC LIMIT ?",
        &[arg(), db::argi(Some(LIMIT))],
    )?;
    let items: Vec<Value> = todos
        .into_iter()
        .map(|r| {
            let due = int_of(&r, "dueAt").map(|t| format!("截止 {}", clock(t))).unwrap_or_default();
            json!({
                "id": r.get("id").cloned().unwrap_or(Value::Null),
                "title": r.get("title").cloned().unwrap_or(Value::Null),
                "meta": join_meta(&[str_of(&r, "status"), due]),
                "target": "/todo"
            })
        })
        .collect();
    groups.push(json!({ "module": "todo", "label": "待办", "items": items }));

    let schedules = db::query(
        conn,
        "SELECT id, title, start_at, place FROM schedule WHERE title LIKE ? ESCAPE '\\' OR COALESCE(place,'') LIKE ? ESCAPE '\\' ORDER BY start_at DESC LIMIT ?",
        &[arg(), arg(), db::argi(Some(LIMIT))],
    )?;
    let items: Vec<Value> = schedules
        .into_iter()
        .map(|r| {
            let when = int_of(&r, "startAt").map(clock).unwrap_or_default();
            json!({
                "id": r.get("id").cloned().unwrap_or(Value::Null),
                "title": r.get("title").cloned().unwrap_or(Value::Null),
                "meta": join_meta(&[when, str_of(&r, "place")]),
                "target": "/schedule"
            })
        })
        .collect();
    groups.push(json!({ "module": "schedule", "label": "日程", "items": items }));

    let mails = db::query(
        conn,
        "SELECT id, subject, from_name, from_addr, sent_at FROM mail WHERE subject LIKE ? ESCAPE '\\' OR COALESCE(from_addr,'') LIKE ? ESCAPE '\\' OR COALESCE(from_name,'') LIKE ? ESCAPE '\\' ORDER BY sent_at DESC LIMIT ?",
        &[arg(), arg(), arg(), db::argi(Some(LIMIT))],
    )?;
    let items: Vec<Value> = mails
        .into_iter()
        .map(|r| {
            let title = {
                let s = str_of(&r, "subject");
                if s.is_empty() { "（无主题）".to_string() } else { s }
            };
            let from = {
                let name = str_of(&r, "fromName");
                if name.is_empty() { str_of(&r, "fromAddr") } else { name }
            };
            let sent = int_of(&r, "sentAt").map(clock).unwrap_or_default();
            json!({
                "id": r.get("id").cloned().unwrap_or(Value::Null),
                "title": title,
                "meta": join_meta(&[from, sent]),
                "target": "/mail"
            })
        })
        .collect();
    groups.push(json!({ "module": "mail", "label": "邮件", "items": items }));

    let feeds = db::query(
        conn,
        "SELECT i.id, i.title, i.published_at, s.title AS source_title, \
                COALESCE(i.summary,'') AS summary, COALESCE(i.content,'') AS content \
         FROM feed_item i LEFT JOIN feed_source s ON s.id = i.source_id \
         WHERE i.title LIKE ? ESCAPE '\\' OR COALESCE(i.summary,'') LIKE ? ESCAPE '\\' OR COALESCE(i.content,'') LIKE ? ESCAPE '\\' \
         ORDER BY i.published_at DESC LIMIT ?",
        &[arg(), arg(), arg(), db::argi(Some(LIMIT))],
    )?;
    let items: Vec<Value> = feeds
        .into_iter()
        .map(|r| {
            let id = str_of(&r, "id");
            let published = int_of(&r, "publishedAt").map(clock).unwrap_or_default();
            let title_hit = str_of(&r, "title").to_lowercase().contains(&keyword.to_lowercase());
            let snippet = if title_hit {
                None
            } else {
                snippet_of(&[str_of(&r, "summary"), str_of(&r, "content")], &keyword)
            };
            json!({
                "id": id,
                "title": r.get("title").cloned().unwrap_or(Value::Null),
                "meta": join_meta(&[str_of(&r, "sourceTitle"), published]),
                "snippet": snippet,
                "target": format!("/feed?item={}", id)
            })
        })
        .collect();
    groups.push(json!({ "module": "feed", "label": "信息流", "items": items }));


    let cities = db::query(
        conn,
        "SELECT id, name, adm1, adm2 FROM weather_city WHERE name LIKE ? ESCAPE '\\' ORDER BY is_home DESC, sort ASC LIMIT ?",
        &[arg(), db::argi(Some(LIMIT))],
    )?;
    let items: Vec<Value> = cities
        .into_iter()
        .map(|r| {
            let meta = join_meta(&[str_of(&r, "adm1"), str_of(&r, "adm2")]);
            json!({
                "id": r.get("id").cloned().unwrap_or(Value::Null),
                "title": r.get("name").cloned().unwrap_or(Value::Null),
                "meta": if meta.is_empty() { "城市".to_string() } else { meta },
                "target": "/weather"
            })
        })
        .collect();
    groups.push(json!({ "module": "weather", "label": "城市", "items": items }));

    let projects = db::query(
        conn,
        "SELECT id, name, description, status FROM project WHERE name LIKE ? ESCAPE '\\' OR COALESCE(description,'') LIKE ? ESCAPE '\\' \
         ORDER BY archived_at IS NOT NULL, updated_at DESC LIMIT ?",
        &[arg(), arg(), db::argi(Some(LIMIT))],
    )?;
    let items: Vec<Value> = projects
        .into_iter()
        .map(|r| {
            let id = str_of(&r, "id");
            let desc = str_of(&r, "description");
            let brief: String = desc.chars().take(24).collect();
            json!({
                "id": id,
                "title": r.get("name").cloned().unwrap_or(Value::Null),
                "meta": join_meta(&[str_of(&r, "status"), brief]),
                "target": format!("/projects?project={}", id)
            })
        })
        .collect();
    groups.push(json!({ "module": "project", "label": "项目", "items": items }));

    let kept: Vec<Value> = groups
        .into_iter()
        .filter(|g| g.get("items").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false))
        .collect();
    let total: usize = kept
        .iter()
        .map(|g| g.get("items").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0))
        .sum();
    Ok(json!({ "keyword": keyword, "total": total, "groups": kept }))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "query" => query(conn, p),
        other => Err(ApiError::not_migrated(&format!("search:{}", other))),
    }
}
