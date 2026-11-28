//! 信息流领域：分组、订阅源、文章列表与已读/星标（对齐 electron/services/feed.cjs 的本地部分）。
//! 刷新（抓 RSS/Atom）与全文抽取依赖 HTTP，尚未移植：refresh/importOPML 返回 NOT_MIGRATED。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

const GROUP_COLORS: [&str; 7] = ["#0f766e", "#2563eb", "#7c3aed", "#c2410c", "#0891b2", "#db2777", "#65a30d"];

fn opt_id(p: &Value) -> String {
    match p {
        Value::String(s) => s.clone(),
        other => other.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    }
}

fn opt_ids(p: &Value) -> Vec<String> {
    p.as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

fn groups(conn: &Connection) -> Result<Value, ApiError> {
    Ok(Value::Array(db::query(conn, "SELECT * FROM feed_group ORDER BY name ASC", &[])?))
}

fn default_group(conn: &Connection) -> Result<Option<Value>, ApiError> {
    if let Some(row) = db::query_one(conn, "SELECT * FROM feed_group WHERE is_default = 1 LIMIT 1", &[])? {
        return Ok(Some(row));
    }
    Ok(db::query_one(
        conn,
        "SELECT * FROM feed_group ORDER BY name ASC, id ASC LIMIT 1",
        &[],
    )?)
}

fn add_group(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::new("GROUP_NAME_REQUIRED", "分类名不能为空"));
    }
    db::with_tx(conn, |c| {
        if db::query_one(c, "SELECT id FROM feed_group WHERE lower(name) = lower(?)", &[db::arg(Some(name.clone()))])?.is_some() {
            return Err(ApiError::new("GROUP_NAME_EXISTS", "分类名已存在"));
        }
        let n = db::scalar_i64(c, "SELECT COUNT(*) FROM feed_group", &[]).unwrap_or(0);
        let id = db::uid("grp");
        db::exec(
            c,
            "INSERT INTO feed_group (id,name,color,is_default) VALUES (?,?,?,0)",
            &[
                db::arg(Some(id)),
                db::arg(Some(name)),
                db::arg(Some(GROUP_COLORS[(n as usize) % GROUP_COLORS.len()].to_string())),
            ],
        )?;
        groups(c)
    })
}

fn update_group(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    db::with_tx(conn, |c| {
        if db::query_one(c, "SELECT id FROM feed_group WHERE id = ?", &[db::arg(Some(id.clone()))])?.is_none() {
            return Err(ApiError::new("GROUP_NOT_FOUND", "分类不存在"));
        }
        if name.is_empty() {
            return Err(ApiError::new("GROUP_NAME_REQUIRED", "分类名不能为空"));
        }
        if db::query_one(
            c,
            "SELECT id FROM feed_group WHERE lower(name) = lower(?) AND id <> ?",
            &[db::arg(Some(name.clone())), db::arg(Some(id.clone()))],
        )?
        .is_some()
        {
            return Err(ApiError::new("GROUP_NAME_EXISTS", "分类名已存在"));
        }
        db::exec(c, "UPDATE feed_group SET name = ? WHERE id = ?", &[db::arg(Some(name)), db::arg(Some(id.clone()))])?;
        groups(c)
    })
}

fn remove_group(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let cur = db::query_one(c, "SELECT * FROM feed_group WHERE id = ?", &[db::arg(Some(id.clone()))])?
            .ok_or_else(|| ApiError::new("GROUP_NOT_FOUND", "分类不存在"))?;
        if cur.get("isDefault").and_then(|v| v.as_i64()).unwrap_or(0) == 1 {
            return Err(ApiError::new("GROUP_IS_DEFAULT", "默认分类不能删除"));
        }
        let def = default_group(c)?.ok_or_else(|| ApiError::new("GROUP_DEFAULT_MISSING", "缺少默认分类"))?;
        let def_id = def.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let moved = db::exec(c, "UPDATE feed_source SET group_id = ? WHERE group_id = ?", &[db::arg(Some(def_id)), db::arg(Some(id.clone()))])?;
        db::exec(c, "DELETE FROM feed_group WHERE id = ?", &[db::arg(Some(id))])?;
        Ok(json!({ "groups": groups(c)?, "count": moved, "defaultGroup": def }))
    })
}

fn sources(conn: &Connection) -> Result<Value, ApiError> {
    Ok(Value::Array(db::query(
        conn,
        "SELECT s.*, g.name AS group_name FROM feed_source s LEFT JOIN feed_group g ON g.id = s.group_id ORDER BY s.id ASC",
        &[],
    )?))
}

fn add_source(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let url = p.get("url").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if url.is_empty() {
        return Err(ApiError::new("SOURCE_URL_REQUIRED", "订阅地址不能为空"));
    }
    db::with_tx(conn, |c| {
        if db::query_one(c, "SELECT id FROM feed_source WHERE url = ?", &[db::arg(Some(url.clone()))])?.is_some() {
            return Err(ApiError::new("SOURCE_EXISTS", "订阅已存在"));
        }
        let fallback = default_group(c)?;
        let group_id = p
            .get("groupId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| fallback.and_then(|g| g.get("id").and_then(|v| v.as_str()).map(|s| s.to_string())));
        let title = p.get("title").and_then(|v| v.as_str()).unwrap_or(&url).to_string();
        let interval = p.get("intervalMin").and_then(|v| v.as_i64()).unwrap_or(60);
        let id = db::uid("src");
        db::exec(
            c,
            "INSERT INTO feed_source (id,url,title,group_id,interval_min,enabled,last_fetch_at,etag) VALUES (?,?,?,?,?,?,?,?)",
            &[
                db::arg(Some(id.clone())),
                db::arg(Some(url)),
                db::arg(Some(title)),
                db::arg(group_id),
                db::argi(Some(interval)),
                db::argi(Some(1)),
                Value::Null,
                Value::Null,
            ],
        )?;
        db::query_one(c, "SELECT * FROM feed_source WHERE id = ?", &[db::arg(Some(id))])?
            .ok_or_else(|| ApiError::not_found("feed_source"))
    })
}

fn remove_source(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        db::exec(c, "DELETE FROM feed_source WHERE id = ?", &[db::arg(Some(id.clone()))])?;
        db::exec(c, "DELETE FROM feed_deleted WHERE source_id = ?", &[db::arg(Some(id))])?;
        Ok(json!(true))
    })
}

fn toggle_source(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    db::with_tx(conn, |c| {
        db::exec(
            c,
            "UPDATE feed_source SET enabled = ? WHERE id = ?",
            &[db::argi(Some(if enabled { 1 } else { 0 })), db::arg(Some(id.clone()))],
        )?;
        db::query_one(c, "SELECT * FROM feed_source WHERE id = ?", &[db::arg(Some(id))])?
            .ok_or_else(|| ApiError::not_found("feed_source"))
    })
}

fn update_source(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let cur = db::query_one(c, "SELECT * FROM feed_source WHERE id = ?", &[db::arg(Some(id.clone()))])?
            .ok_or_else(|| ApiError::new("SOURCE_NOT_FOUND", "订阅不存在"))?;
        let cur_url = cur.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = p.get("url").and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or(cur_url.clone());
        if url != cur_url
            && db::query_one(
                c,
                "SELECT id FROM feed_source WHERE url = ? AND id <> ?",
                &[db::arg(Some(url.clone())), db::arg(Some(id.clone()))],
            )?
            .is_some()
        {
            return Err(ApiError::new("SOURCE_EXISTS", "订阅已存在"));
        }
        let title = p
            .get("title")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| url.clone());
        let group_id = match p.get("groupId") {
            Some(Value::Null) | None => cur.get("groupId").cloned().unwrap_or(Value::Null),
            Some(Value::String(s)) => json!(s),
            _ => Value::Null,
        };
        let interval = p
            .get("intervalMin")
            .and_then(|v| v.as_i64())
            .filter(|n| *n > 0)
            .unwrap_or_else(|| cur.get("intervalMin").and_then(|v| v.as_i64()).unwrap_or(60));
        if url != cur_url {
            db::exec(
                c,
                "UPDATE feed_source SET url = ?, title = ?, group_id = ?, interval_min = ?, etag = NULL, last_fetch_at = NULL WHERE id = ?",
                &[
                    db::arg(Some(url)),
                    db::arg(Some(title)),
                    group_id,
                    db::argi(Some(interval)),
                    db::arg(Some(id.clone())),
                ],
            )?;
        } else {
            db::exec(
                c,
                "UPDATE feed_source SET url = ?, title = ?, group_id = ?, interval_min = ? WHERE id = ?",
                &[
                    db::arg(Some(url)),
                    db::arg(Some(title)),
                    group_id,
                    db::argi(Some(interval)),
                    db::arg(Some(id.clone())),
                ],
            )?;
        }
        db::query_one(c, "SELECT * FROM feed_source WHERE id = ?", &[db::arg(Some(id))])?
            .ok_or_else(|| ApiError::not_found("feed_source"))
    })
}

fn items(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let mut where_: Vec<String> = vec!["1=1".into()];
    let mut args: Vec<Value> = Vec::new();
    if let Some(sid) = p.get("sourceId").and_then(|v| v.as_str()) {
        where_.push("i.source_id = ?".into());
        args.push(db::arg(Some(sid.to_string())));
    }
    if let Some(g) = p.get("group").and_then(|v| v.as_str()) {
        where_.push("s.group_id = ?".into());
        args.push(db::arg(Some(g.to_string())));
    }
    match p.get("kind").and_then(|v| v.as_str()).unwrap_or("all") {
        "unread" => where_.push("i.read = 0".into()),
        "starred" => where_.push("i.starred = 1".into()),
        "later" => where_.push("i.read_later = 1".into()),
        _ => {}
    }
    let sql = format!(
        "SELECT i.id, i.source_id, i.guid, i.title, i.link, i.author, i.summary, i.content, i.published_at, i.read, i.starred, i.read_later, s.title AS source_title \
         FROM feed_item i LEFT JOIN feed_source s ON s.id = i.source_id WHERE {} ORDER BY i.published_at DESC",
        where_.join(" AND ")
    );
    Ok(Value::Array(db::query(conn, &sql, &args)?))
}

fn item_raw(conn: &Connection, id: &str) -> Result<Value, ApiError> {
    db::query_one(conn, "SELECT * FROM feed_item WHERE id = ?", &[db::arg(Some(id.into()))])?
        .ok_or_else(|| ApiError::new("FEED_ITEM_NOT_FOUND", "文章不存在"))
}

/// 详情：不做原文全文抽取（需要 HTTP），按 RSS 正文返回，fullText 依据正文长度判断。
fn detail(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    let row = item_raw(conn, &id)?;
    let mut out = row.clone();
    let content = row.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let complete = content.chars().count() >= 600;
    out["fullText"] = json!(complete);
    out["fullFetchAt"] = row.get("fullFetchAt").cloned().unwrap_or(Value::Null);
    out["fullFetchOk"] = json!(complete);
    Ok(out)
}

fn mark_read(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        db::exec(c, "UPDATE feed_item SET read = 1 WHERE id = ?", &[db::arg(Some(id.clone()))])?;
        item_raw(c, &id)
    })
}

fn toggle_flag(conn: &Connection, p: &Value, col: &str) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let cur = db::query_one(c, &format!("SELECT {} FROM feed_item WHERE id = ?", col), &[db::arg(Some(id.clone()))])?
            .ok_or_else(|| ApiError::new("FEED_ITEM_NOT_FOUND", "文章不存在"))?;
        let on = cur.get(col).and_then(|v| v.as_i64()).unwrap_or(0) != 0;
        db::exec(
            c,
            &format!("UPDATE feed_item SET {} = ? WHERE id = ?", col),
            &[db::argi(Some(if on { 0 } else { 1 })), db::arg(Some(id.clone()))],
        )?;
        item_raw(c, &id)
    })
}

fn mark_read_many(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let ids = opt_ids(p);
    if ids.is_empty() {
        return Ok(json!(0));
    }
    db::with_tx(conn, |c| {
        let marks = vec!["?"; ids.len()].join(",");
        let mut args: Vec<Value> = ids.iter().map(|s| db::arg(Some(s.clone()))).collect();
        args.shrink_to_fit();
        let n = db::exec(c, &format!("UPDATE feed_item SET read = 1 WHERE id IN ({})", marks), &args)?;
        Ok(json!(n))
    })
}

fn remove_items(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let ids = opt_ids(p);
    if ids.is_empty() {
        return Ok(json!(0));
    }
    db::with_tx(conn, |c| {
        let marks = vec!["?"; ids.len()].join(",");
        let args: Vec<Value> = ids.iter().map(|s| db::arg(Some(s.clone()))).collect();
        let mut tomb_args: Vec<Value> = vec![db::argi(Some(db::now_ms()))];
        tomb_args.extend(args.clone());
        db::exec(
            c,
            &format!(
                "INSERT OR REPLACE INTO feed_deleted (source_id, guid, deleted_at) SELECT source_id, guid, ? FROM feed_item WHERE id IN ({})",
                marks
            ),
            &tomb_args,
        )?;
        let n = db::exec(c, &format!("DELETE FROM feed_item WHERE id IN ({})", marks), &args)?;
        Ok(json!(n))
    })
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "groups" => groups(conn),
        "addGroup" => add_group(conn, p),
        "updateGroup" => update_group(conn, p),
        "removeGroup" => remove_group(conn, p),
        "sources" => sources(conn),
        "addSource" => add_source(conn, p),
        "removeSource" => remove_source(conn, p),
        "toggleSource" => toggle_source(conn, p),
        "updateSource" => update_source(conn, p),
        "items" => items(conn, p),
        "detail" => detail(conn, p),
        "markRead" => mark_read(conn, p),
        "markReadMany" => mark_read_many(conn, p),
        "removeItems" => remove_items(conn, p),
        "toggleStar" => toggle_flag(conn, p, "starred"),
        "toggleLater" => toggle_flag(conn, p, "read_later"),
        "refresh" => Err(ApiError::new("NOT_MIGRATED", "Tauri 版暂未接入 RSS 抓取（refresh）")),
        "importOPML" | "exportOPML" => Err(ApiError::new("NOT_MIGRATED", "Tauri 版暂未支持 OPML 导入导出")),
        other => Err(ApiError::not_migrated(&format!("feed:{}", other))),
    }
}
