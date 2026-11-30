//! 信息流领域：分组、订阅源、文章列表与已读/星标（对齐 electron/services/feed.cjs 的本地部分）。
//! 抓取刷新（RSS/Atom）已在 refresh 里实现；OPML 导出与导入（importOPML）都在本文件里做，不落盘。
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

/// db::query 会把 is_default 这类 0/1 列转成 JSON 布尔，所以判定不能只看 as_i64。
fn truthy(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| v.as_i64().unwrap_or(0) != 0)
}

fn remove_group(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let cur = db::query_one(c, "SELECT * FROM feed_group WHERE id = ?", &[db::arg(Some(id.clone()))])?
            .ok_or_else(|| ApiError::new("GROUP_NOT_FOUND", "分类不存在"))?;
        if cur.get("isDefault").map(truthy).unwrap_or(false) {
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
    let mut rows = db::query(conn, &sql, &args)?;
    // 旧数据里 summary 可能带着未解码的标签文本，列表里直接显示会很难看；读取时再剥一次。
    for row in rows.iter_mut() {
        if let Some(sum) = row.get("summary").and_then(|v| v.as_str()) {
            if sum.contains('<') && sum.contains('>') {
                row["summary"] = json!(crate::rss::strip_html(sum));
            }
        }
    }
    Ok(Value::Array(rows))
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
    // 兼容修复前入库的旧文章：当时实体化 HTML 没解码，content_html 为空、正文里直接是标签文本。
    // 这里在读取时兜底，把带标签的正文当作 HTML 交给阅读器，不必等下一次抓取。
    let html = row.get("contentHtml").and_then(|v| v.as_str()).unwrap_or("");
    if html.trim().is_empty() && content.contains('<') && content.contains('>') {
        out["contentHtml"] = json!(content);
        out["content"] = json!(crate::rss::strip_html(content));
    }
    let content = out.get("content").and_then(|v| v.as_str()).unwrap_or("");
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
        let json_key = if col == "read_later" { "readLater" } else { col };
        let on = db::boolv(&cur, json_key).unwrap_or(false);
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


/// 抓取订阅源并落库（对齐 electron/services/feed.cjs 的 refresh）。
/// 单个源失败只记账，不影响其他源；guid 幂等、content_hash 变化才更新。
///
/// 这个函数全程持有连接锁，只给「已经拿着锁」的调用方用；
/// 渲染层触发的 feed.refresh 走 refresh_detached()——网络阶段不占锁。
fn refresh(
    conn: &Connection,
    data_dir: Option<&std::path::Path>,
    p: &Value,
) -> Result<Value, ApiError> {
    let targets = refresh_targets(conn, p)?;
    let fetched = fetch_all(&targets, data_dir);
    store_fetched(conn, &fetched, data_dir)
}

/// 网络阶段的产物：一个源一条，成功失败都在这里，落库时不再碰网络。
struct FetchedSource {
    id: String,
    title: String,
    url: String,
    result: Result<crate::rss::FetchOutcome, ApiError>,
}

/// 只读：取出这次要抓的源，不碰网络（几十毫秒就能放锁）。
fn refresh_targets(conn: &Connection, p: &Value) -> Result<Vec<Value>, ApiError> {
    let source_id = p.get("sourceId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sources = if source_id.is_empty() {
        db::query(conn, "SELECT * FROM feed_source WHERE enabled = 1", &[])?
    } else {
        db::query(conn, "SELECT * FROM feed_source WHERE id = ?", &[db::arg(Some(source_id.clone()))])?
    };
    if sources.is_empty() {
        return Err(ApiError::new("SOURCE_NOT_FOUND", "没有可刷新的订阅源"));
    }
    Ok(sources)
}

/// 网络阶段：串行抓取，单源失败只记账并写日志。**不加库锁**，慢也不会挡住别的 IPC。
fn fetch_all(sources: &[Value], data_dir: Option<&std::path::Path>) -> Vec<FetchedSource> {
    let mut out: Vec<FetchedSource> = Vec::with_capacity(sources.len());
    for source in sources {
        let sid = source.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = source.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let title = source.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let etag = source.get("etag").and_then(|v| v.as_str()).map(|s| s.to_string());
        let last_fetch = source.get("lastFetchAt").and_then(|v| v.as_i64());
        let result = crate::rss::fetch_feed(&url, etag.as_deref(), last_fetch);
        if let (Err(e), Some(dir)) = (&result, data_dir) {
            crate::domains::log::note(
                dir,
                "error",
                "feed",
                &format!("抓取订阅源失败 {} {}({})：{}", title, url, e.code, e.message),
            );
        }
        out.push(FetchedSource { id: sid, title, url, result });
    }
    out
}

/// 落库阶段：抓完一次性写库，计数器与错误列表在这里汇总。
fn store_fetched(
    conn: &Connection,
    fetched: &[FetchedSource],
    data_dir: Option<&std::path::Path>,
) -> Result<Value, ApiError> {
    let mut added = 0i64;
    let mut updated = 0i64;
    let mut skipped = 0i64;
    let mut deleted = 0i64;
    let mut failed = 0i64;
    let mut errors: Vec<Value> = Vec::new();

    for f in fetched {
        let sid = f.id.clone();
        let title = f.title.clone();
        let url = f.url.clone();
        let fetched = match &f.result {
            Ok(v) => v,
            Err(e) => {
                failed += 1;
                errors.push(json!({ "sourceId": sid, "url": url, "message": e.message }));
                continue;
            }
        };
        if fetched.not_modified {
            skipped += 1;
            db::exec(
                conn,
                "UPDATE feed_source SET last_fetch_at = ?, etag = ? WHERE id = ?",
                &[
                    db::argi(Some(db::now_ms())),
                    db::arg(fetched.etag.clone()),
                    db::arg(Some(sid.clone())),
                ],
            )?;
            continue;
        }
        let head = fetched.xml.trim_start().to_ascii_lowercase();
        if head.starts_with("<html") || head.starts_with("<!doctype html") {
            failed += 1;
            if let Some(dir) = data_dir {
                crate::domains::log::note(
                    dir,
                    "error",
                    "feed",
                    &format!("抓取订阅源失败 {} {}(RETURNED_HTML)：返回的是网页而不是 RSS", title, url),
                );
            }
            errors.push(json!({ "sourceId": sid, "url": url, "message": "RETURNED_HTML" }));
            continue;
        }
        let items = crate::rss::parse_items(&fetched.xml, db::now_ms());
        let mut seen: Vec<String> = Vec::new();
        for item in items {
            let guid = crate::util::sha1_hex(item.key.as_bytes());
            if seen.contains(&guid) {
                continue;
            }
            seen.push(guid.clone());
            let hash_src = if !item.html.is_empty() {
                item.html.clone()
            } else if let Some(c) = item.content.clone() {
                c
            } else {
                item.title.clone()
            };
            let content_hash = crate::util::sha1_hex(hash_src.as_bytes());
            let existing = db::query_one(
                conn,
                "SELECT id, link, content_hash, full_fetch_ok, length(content) AS content_len FROM feed_item WHERE source_id = ? AND guid = ?",
                &[db::arg(Some(sid.clone())), db::arg(Some(guid.clone()))],
            )?;
            match existing {
                None => {
                    let tomb = db::query_one(
                        conn,
                        "SELECT 1 AS hit FROM feed_deleted WHERE source_id = ? AND guid = ?",
                        &[db::arg(Some(sid.clone())), db::arg(Some(guid.clone()))],
                    )?;
                    if tomb.is_some() {
                        deleted += 1;
                        continue;
                    }
                    db::exec(
                        conn,
                        "INSERT INTO feed_item (id,source_id,guid,title,link,author,summary,content,content_html,published_at,read,starred,read_later,content_hash) VALUES (?,?,?,?,?,?,?,?,?,?,0,0,0,?)",
                        &[
                            db::arg(Some(db::uid("item"))),
                            db::arg(Some(sid.clone())),
                            db::arg(Some(guid.clone())),
                            db::arg(Some(item.title.clone())),
                            db::arg(item.link.clone()),
                            db::arg(item.author.clone()),
                            db::arg(item.summary.clone()),
                            db::arg(item.content.clone()),
                            db::arg(Some(item.html.clone())),
                            db::argi(Some(item.published_at)),
                            db::arg(Some(content_hash.clone())),
                        ],
                    )?;
                    added += 1;
                }
                Some(hit) => {
                    let old_hash = hit.get("contentHash").and_then(|v| v.as_str()).unwrap_or("");
                    if old_hash != content_hash {
                        let id = hit.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let old_link = hit.get("link").and_then(|v| v.as_str()).unwrap_or("");
                        let full_ok = hit.get("fullFetchOk").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
                        let old_len = hit.get("contentLen").and_then(|v| v.as_i64()).unwrap_or(0);
                        let new_len = item.content.as_deref().unwrap_or("").chars().count() as i64;
                        let keep_full = full_ok && old_link == item.link.as_deref().unwrap_or("") && new_len < old_len;
                        if keep_full {
                            db::exec(
                                conn,
                                "UPDATE feed_item SET title = ?, link = ?, author = ?, summary = ?, published_at = ?, content_hash = ? WHERE id = ?",
                                &[
                                    db::arg(Some(item.title.clone())),
                                    db::arg(item.link.clone()),
                                    db::arg(item.author.clone()),
                                    db::arg(item.summary.clone()),
                                    db::argi(Some(item.published_at)),
                                    db::arg(Some(content_hash.clone())),
                                    db::arg(Some(id.clone())),
                                ],
                            )?;
                        } else {
                            db::exec(
                                conn,
                                "UPDATE feed_item SET title = ?, link = ?, author = ?, summary = ?, content = ?, content_html = ?, published_at = ?, content_hash = ?, full_fetch_at = NULL, full_fetch_ok = 0 WHERE id = ?",
                                &[
                                    db::arg(Some(item.title.clone())),
                                    db::arg(item.link.clone()),
                                    db::arg(item.author.clone()),
                                    db::arg(item.summary.clone()),
                                    db::arg(item.content.clone()),
                                    db::arg(Some(item.html.clone())),
                                    db::argi(Some(item.published_at)),
                                    db::arg(Some(content_hash.clone())),
                                    db::arg(Some(id.clone())),
                                ],
                            )?;
                        }
                        updated += 1;
                    }
                }
            }
        }
        db::exec(
            conn,
            "UPDATE feed_source SET last_fetch_at = ?, etag = ? WHERE id = ?",
            &[
                db::argi(Some(db::now_ms())),
                db::arg(fetched.etag.clone()),
                db::arg(Some(sid.clone())),
            ],
        )?;
    }

    Ok(json!({
        "added": added, "updated": updated, "skipped": skipped,
        "deleted": deleted, "failed": failed, "errors": errors
    }))
}

/// 渲染层入口：取源 → 放锁 → 抓网络 → 再拿锁一次性落库。
/// 原实现从进 handle 到返回全程持有全局连接锁，抓一个不可达的源要 20s 以上，
/// 期间所有其他 IPC（点导航、切 tab、读待办）都排在锁后面（实测 todo.stats 等了 21.3s）。
pub fn refresh_detached(state: &crate::AppState, p: &Value) -> Result<Value, ApiError> {
    let targets = {
        let conn = state
            .conn
            .lock()
            .map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
        refresh_targets(&conn, p)?
    };
    // 网络阶段不持锁：这一步可能几十秒，期间其他页面照常读写
    let fetched = fetch_all(&targets, Some(&state.data_dir));
    let conn = state
        .conn
        .lock()
        .map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
    store_fetched(&conn, &fetched, Some(&state.data_dir))
}

/// OPML 属性值转义：& < > " ' 五个字符必须转，否则源名里的引号/尖括号会把 XML 拆坏。
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// 单条订阅的 outline；标题为空时退回 URL，保证 text/title 总有值（同 Electron 的写法）。
fn source_outline(s: &Value, indent: &str) -> String {
    let url = s.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let title = s
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|t| !t.is_empty())
        .unwrap_or(url);
    format!(
        "{}<outline type=\"rss\" text=\"{}\" title=\"{}\" xmlUrl=\"{}\"/>",
        indent,
        xml_escape(title),
        xml_escape(title),
        xml_escape(url)
    )
}

/// OPML 属性值反转义（导入用）：XML 五个实体 + 数字实体，其余原样保留。
fn xml_unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = match rest.find(';') {
            Some(e) if e <= 10 => e,
            _ => {
                out.push('&');
                rest = &rest[1..];
                continue;
            }
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other if other.starts_with("#x") || other.starts_with("#X") => {
                u32::from_str_radix(&other[2..], 16).ok().and_then(char::from_u32)
            }
            other if other.starts_with('#') => {
                other[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => {
                out.push('&');
                out.push_str(ent);
                out.push(';');
            }
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 解析一个标签里的属性（键名统一小写）。只用双引号/单引号包住的值，
/// 裸值（少数导出器会写 `xmlUrl=http://...`）也收，碰到空白或 `/>` 结束。
fn tag_attrs(tag: &str) -> Vec<(String, String)> {
    let bytes: Vec<char> = tag.chars().collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        // 跳过空白与斜杠
        if bytes[i].is_whitespace() || bytes[i] == '/' || bytes[i] == '<' || bytes[i] == '>' {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_whitespace() && bytes[i] != '=' && bytes[i] != '>' && bytes[i] != '/' {
            i += 1;
        }
        let key: String = bytes[start..i].iter().collect::<String>().to_lowercase();
        while i < bytes.len() && bytes[i].is_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != '=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_whitespace() {
            i += 1;
        }
        let value: String = if i < bytes.len() && (bytes[i] == '"' || bytes[i] == '\'') {
            let quote = bytes[i];
            i += 1;
            let vstart = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v: String = bytes[vstart..i.min(bytes.len())].iter().collect();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let vstart = i;
            while i < bytes.len() && !bytes[i].is_whitespace() && bytes[i] != '>' {
                i += 1;
            }
            bytes[vstart..i].iter().collect()
        };
        if !key.is_empty() {
            out.push((key, xml_unescape(&value)));
        }
    }
    out
}

/// 扫描 OPML 里所有 `<outline …>` / `</outline>`，按嵌套深度还原分组：
/// 有 xmlUrl 的是订阅源，它的分组取最近的祖先 outline 的 text/title。
fn parse_opml(text: &str) -> Vec<(Option<String>, String, String)> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut stack: Vec<String> = Vec::new();
    let mut sources: Vec<(Option<String>, String, String)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        if chars[i] != '<' {
            i += 1;
            continue;
        }
        // 读完整一个标签；引号里的 '>' 不算结束
        let start = i;
        let mut j = i + 1;
        let mut quote: Option<char> = None;
        while j < n {
            let ch = chars[j];
            match quote {
                Some(q) => {
                    if ch == q {
                        quote = None;
                    }
                }
                None => {
                    if ch == '"' || ch == '\'' {
                        quote = Some(ch);
                    } else if ch == '>' {
                        break;
                    }
                }
            }
            j += 1;
        }
        if j >= n {
            break;
        }
        let tag: String = chars[start..=j].iter().collect();
        let head = tag.to_lowercase();
        if head.starts_with("<outline") {
            let self_closing = tag.trim_end().ends_with("/>");
            let attrs = tag_attrs(&tag);
            let pick = |names: &[&str]| -> Option<String> {
                for (k, v) in &attrs {
                    if names.iter().any(|name| name == k) && !v.trim().is_empty() {
                        return Some(v.trim().to_string());
                    }
                }
                None
            };
            match pick(&["xmlurl", "url"]) {
                Some(url) => {
                    let group = stack.iter().rev().find(|g| !g.is_empty()).cloned();
                    let title = pick(&["text", "title"]).unwrap_or_else(|| url.clone());
                    sources.push((group, title, url));
                    if !self_closing {
                        stack.push(String::new()); // 订阅源占一层，保证 </outline> 能对上
                    }
                }
                None if !self_closing => stack.push(pick(&["text", "title"]).unwrap_or_default()),
                None => {}
            }
        } else if head.starts_with("</outline") {
            stack.pop();
        }
        i = j + 1;
    }
    sources
}

/// 导入 OPML：同一个 URL 只留一条（库内已有或文件内重复都算跳过）。
/// 返回值：{ imported, skipped, groups, total }
fn import_opml(conn: &Connection, text: &str) -> Result<Value, ApiError> {
    if text.trim().is_empty() {
        return Err(ApiError::new("OPML_EMPTY", "OPML 文件是空的"));
    }
    let sources = parse_opml(text);
    if sources.is_empty() {
        return Err(ApiError::new(
            "OPML_NO_SOURCE",
            "没有在文件里找到订阅源（需要 <outline xmlUrl=\"…\">）",
        ));
    }
    db::with_tx(conn, |c| {
        let fallback = default_group(c)?
            .and_then(|g| g.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()));
        let mut imported = 0i64;
        let mut skipped = 0i64;
        let mut created_groups: Vec<(String, String)> = Vec::new();
        for (group, title, url) in sources {
            let url = url.trim().to_string();
            if url.is_empty() {
                skipped += 1;
                continue;
            }
            if db::query_one(c, "SELECT id FROM feed_source WHERE url = ?", &[db::arg(Some(url.clone()))])?.is_some() {
                skipped += 1;
                continue;
            }
            // 分组：同名复用（大小写不敏感），没有就建
            let group_id = match group.as_deref().map(|g| g.trim()).filter(|g| !g.is_empty()) {
                Some(name) => {
                    if let Some((_, id)) = created_groups.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                        Some(id.clone())
                    } else if let Some(row) = db::query_one(
                        c,
                        "SELECT id FROM feed_group WHERE lower(name) = lower(?)",
                        &[db::arg(Some(name.to_string()))],
                    )? {
                        row.get("id").and_then(|v| v.as_str()).map(|s| s.to_string())
                    } else {
                        let id = db::uid("grp");
                        db::exec(
                            c,
                            "INSERT INTO feed_group (id, name) VALUES (?,?)",
                            &[db::arg(Some(id.clone())), db::arg(Some(name.to_string()))],
                        )?;
                        created_groups.push((name.to_string(), id.clone()));
                        Some(id)
                    }
                }
                None => fallback.clone(),
            };
            let id = db::uid("src");
            db::exec(
                c,
                "INSERT INTO feed_source (id,url,title,group_id,interval_min,enabled,last_fetch_at,etag) VALUES (?,?,?,?,?,?,?,?)",
                &[
                    db::arg(Some(id)),
                    db::arg(Some(url)),
                    db::arg(Some(title)),
                    db::arg(group_id),
                    db::argi(Some(60)),
                    db::argi(Some(1)),
                    Value::Null,
                    Value::Null,
                ],
            )?;
            imported += 1;
        }
        Ok(json!({
            "imported": imported,
            "skipped": skipped,
            "groups": created_groups.len(),
        }))
    })
}

/// 导出 OPML 2.0 文本（对齐 Electron 的 exportOPML）。只返回字符串、不落盘：
/// 落盘由 settings 的 exportData 负责，渲染层拿到文本自己触发下载。
/// 结构：非默认分组各套一层 outline，默认分组与失配分组摊平到 body 直接层。
fn export_opml(conn: &Connection) -> Result<String, ApiError> {
    let gs = db::query(conn, "SELECT * FROM feed_group ORDER BY name ASC, id ASC", &[])?;
    let ss = db::query(conn, "SELECT * FROM feed_source ORDER BY id ASC", &[])?;
    // 默认分组直接复用 default_group()：db::query 把 is_default 转成了 bool，
    // 这里不能再按整数 1 判；顺带拿到「没有 is_default 行时退回名字最前一条」的兜底
    let default_id = default_group(conn)?
        .and_then(|g| g.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()));

    // 统计口径：至少导出过一个订阅的分组才计数（含被摊平的默认分组），
    // 免得面板报「导出了 5 个分组」但 OPML 里只有 2 个 outline。
    let mut groups_out = 0i64;
    for g in &gs {
        let gid = g.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if ss.iter().any(|s| s.get("groupId").and_then(|v| v.as_str()) == Some(gid)) {
            groups_out += 1;
        }
    }

    let mut lines: Vec<String> = vec![
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>".to_string(),
        "<opml version=\"2.0\">".to_string(),
        "  <head>".to_string(),
        "    <title>几件事 · 订阅</title>".to_string(),
        // OPML 的 dateCreated 要 RFC822；这里复用 util::http_date（GMT），
        // 不为了时区差几位再写一份日期格式化
        format!("    <dateCreated>{}</dateCreated>", crate::util::http_date(db::now_ms())),
        "  </head>".to_string(),
        "  <body>".to_string(),
    ];

    for g in &gs {
        let gid = g.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if Some(gid) == default_id.as_deref() {
            continue; // 默认分组不套 outline，它的订阅直接放 body 下
        }
        let list: Vec<&Value> = ss
            .iter()
            .filter(|s| s.get("groupId").and_then(|v| v.as_str()) == Some(gid))
            .collect();
        if list.is_empty() {
            continue; // 空分组不输出：导入回别的阅读器时不留空洞
        }
        let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("");
        lines.push(format!("    <outline text=\"{}\" title=\"{}\">", xml_escape(name), xml_escape(name)));
        for s in list {
            lines.push(source_outline(s, "      "));
        }
        lines.push("    </outline>".to_string());
    }

    // 默认分组的订阅 + group_id 为空或指向已不存在分组的老数据，都放 body 直接层
    for s in &ss {
        let gid = s.get("groupId").and_then(|v| v.as_str());
        let known = gid
            .map(|id| gs.iter().any(|g| g.get("id").and_then(|v| v.as_str()) == Some(id)))
            .unwrap_or(false);
        let in_default = match (gid, default_id.as_deref()) {
            (Some(id), Some(def)) => id == def,
            _ => false,
        };
        if in_default || !known {
            lines.push(source_outline(s, "    "));
        }
    }

    lines.push("  </body>".to_string());
    lines.push("</opml>".to_string());

    // 分组/源数只用于日志口径，不再拼进返回值：渲染层要的是纯文本
    let _ = groups_out;
    Ok(lines.join("\n"))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    handle_logged(conn, None, method, p)
}

/// 与 handle 相同，额外的 data_dir 用来把抓取失败写进 <数据目录>/logs（IPC 入口传入）。
pub fn handle_logged(
    conn: &Connection,
    data_dir: Option<&std::path::Path>,
    method: &str,
    p: &Value,
) -> Result<Value, ApiError> {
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
        "refresh" => refresh(conn, data_dir, p),
        // 与 Electron 一致：直接回 OPML 文本，渲染层拿它当 Blob 内容
        "exportOPML" => Ok(json!(export_opml(conn)?)),
        // 导入要解析 XML 并按 guid 去重落库，尚未迁移
        "importOPML" => {
            let text = p.get("text").and_then(|v| v.as_str()).unwrap_or("");
            import_opml(conn, text)
        }
        other => Err(ApiError::not_migrated(&format!("feed:{}", other))),
    }
}
