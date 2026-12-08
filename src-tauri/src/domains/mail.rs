//! 邮件领域：账户、文件夹、列表、详情、已读/星标/删除、规则（对齐 旧版服务/mail.cjs 本地部分）。
//! 同步（IMAP）、发信（SMTP）、连接测试、账户管理与草稿转发给 `crate::mail_net`（对齐 mailNet.cjs）。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

const ACCOUNT_COLUMNS: &str =
    "id,alias,email,protocol,imap_host,imap_port,smtp_host,smtp_port,username,sync_days,enabled,last_sync_at";

fn parse_array(v: &Value) -> Value {
    match v {
        Value::String(s) if !s.is_empty() => serde_json::from_str::<Value>(s)
            .ok()
            .filter(|x| x.is_array())
            .unwrap_or_else(|| json!([])),
        Value::Array(a) => Value::Array(a.clone()),
        _ => json!([]),
    }
}

fn opt_id(p: &Value) -> String {
    match p {
        Value::String(s) => s.clone(),
        other => other.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    }
}

fn accounts(conn: &Connection) -> Result<Value, ApiError> {
    Ok(Value::Array(db::query(
        conn,
        &format!("SELECT {} FROM mail_account ORDER BY alias ASC", ACCOUNT_COLUMNS),
        &[],
    )?))
}

fn folders(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let account_id = p.get("accountId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sql = if account_id.is_empty() {
        "SELECT * FROM mail_folder ORDER BY account_id ASC, kind ASC".to_string()
    } else {
        "SELECT * FROM mail_folder WHERE account_id = ? ORDER BY kind ASC".to_string()
    };
    let rows = if account_id.is_empty() {
        db::query(conn, &sql, &[])?
    } else {
        db::query(conn, &sql, &[db::arg(Some(account_id))])?
    };
    Ok(Value::Array(rows))
}

fn mail_row(conn: &Connection, id: &str) -> Result<Option<Value>, ApiError> {
    Ok(db::query_one(
        conn,
        "SELECT m.*, fo.name AS folder_name, fo.kind AS folder_kind FROM mail m LEFT JOIN mail_folder fo ON fo.id = m.folder_id WHERE m.id = ?",
        &[db::arg(Some(id.into()))],
    )?)
}

fn mail_detail(conn: &Connection, id: &str) -> Result<Value, ApiError> {
    match mail_row(conn, id)? {
        None => Ok(Value::Null),
        Some(row) => {
            let mut r = row;
            let labels = parse_array(r.get("labels").unwrap_or(&Value::Null));
            let to = parse_array(r.get("toAddrs").unwrap_or(&Value::Null));
            let cc = parse_array(r.get("ccAddrs").unwrap_or(&Value::Null));
            r["labels"] = labels;
            r["toAddrs"] = to;
            r["ccAddrs"] = cc;
            let atts = db::query(
                conn,
                "SELECT * FROM mail_attachment WHERE mail_id = ? ORDER BY rowid ASC",
                &[db::arg(Some(id.into()))],
            )?;
            r["attachments"] = Value::Array(atts);
            Ok(r)
        }
    }
}

fn recount_folder(conn: &Connection, folder_id: Option<&str>) -> Result<(), ApiError> {
    if let Some(fid) = folder_id.filter(|s| !s.is_empty()) {
        db::exec(
            conn,
            "UPDATE mail_folder SET unread_count = (SELECT COUNT(*) FROM mail WHERE folder_id = ? AND read = 0) WHERE id = ?",
            &[db::arg(Some(fid.into())), db::arg(Some(fid.into()))],
        )?;
    }
    Ok(())
}

fn list(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let mut where_: Vec<String> = vec!["m.account_id IN (SELECT id FROM mail_account WHERE enabled = 1)".into()];
    let mut args: Vec<Value> = Vec::new();
    if let Some(a) = p.get("accountId").and_then(|v| v.as_str()) {
        where_.push("m.account_id = ?".into());
        args.push(db::arg(Some(a.to_string())));
    }
    if let Some(f) = p.get("folderId").and_then(|v| v.as_str()) {
        where_.push("m.folder_id = ?".into());
        args.push(db::arg(Some(f.to_string())));
    }
    if let Some(k) = p.get("kind").and_then(|v| v.as_str()) {
        where_.push("fo.kind = ?".into());
        args.push(db::arg(Some(k.to_string())));
    }
    if let Some(s) = p.get("search").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        where_.push("(m.subject LIKE ? OR m.from_name LIKE ? OR m.snippet LIKE ?)".into());
        let kw = format!("%{}%", s);
        args.push(db::arg(Some(kw.clone())));
        args.push(db::arg(Some(kw.clone())));
        args.push(db::arg(Some(kw)));
    }
    let truthy = |v: Option<&Value>| match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    };
    if truthy(p.get("unread")) {
        where_.push("m.read = 0".into());
    }
    if truthy(p.get("starred")) {
        where_.push("m.starred = 1".into());
    }
    let sql = format!(
        "SELECT m.*, fo.name AS folder_name, fo.kind AS folder_kind FROM mail m LEFT JOIN mail_folder fo ON fo.id = m.folder_id WHERE {} ORDER BY m.sent_at DESC",
        where_.join(" AND ")
    );
    let rows = db::query(conn, &sql, &args)?;
    Ok(Value::Array(
        rows.into_iter()
            .map(|mut r| {
                r["labels"] = parse_array(r.get("labels").unwrap_or(&Value::Null));
                r["toAddrs"] = parse_array(r.get("toAddrs").unwrap_or(&Value::Null));
                r["ccAddrs"] = parse_array(r.get("ccAddrs").unwrap_or(&Value::Null));
                r
            })
            .collect(),
    ))
}

fn read(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let row = match db::query_one(
            c,
            "SELECT read, folder_id FROM mail WHERE id = ?",
            &[db::arg(Some(id.clone()))],
        )? {
            None => return Ok(Value::Null),
            Some(r) => r,
        };
        let was_read = db::boolv(&row, "read").unwrap_or(false);
        let folder_id = row.get("folderId").and_then(|v| v.as_str()).map(|s| s.to_string());
        if !was_read {
            db::exec(c, "UPDATE mail SET read = 1 WHERE id = ?", &[db::arg(Some(id.clone()))])?;
            recount_folder(c, folder_id.as_deref())?;
        }
        mail_detail(c, &id)
    })
}

fn mark(conn: &Connection, p: &Value, unread: bool) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let row = match db::query_one(
            c,
            "SELECT read, folder_id FROM mail WHERE id = ?",
            &[db::arg(Some(id.clone()))],
        )? {
            None => return Ok(json!(false)),
            Some(r) => r,
        };
        let was_read = db::boolv(&row, "read").unwrap_or(false);
        let folder_id = row.get("folderId").and_then(|v| v.as_str()).map(|s| s.to_string());
        if was_read == unread {
            db::exec(
                c,
                "UPDATE mail SET read = ? WHERE id = ?",
                &[db::argi(Some(if unread { 0 } else { 1 })), db::arg(Some(id))],
            )?;
        }
        recount_folder(c, folder_id.as_deref())?;
        Ok(json!(true))
    })
}

fn toggle_star(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let row = match db::query_one(c, "SELECT starred FROM mail WHERE id = ?", &[db::arg(Some(id.clone()))])? {
            None => return Ok(Value::Null),
            Some(r) => r,
        };
        let on = db::boolv(&row, "starred").unwrap_or(false);
        db::exec(
            c,
            "UPDATE mail SET starred = ? WHERE id = ?",
            &[db::argi(Some(if on { 0 } else { 1 })), db::arg(Some(id))],
        )?;
        Ok(json!(!on))
    })
}

fn remove(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    db::with_tx(conn, |c| {
        let row = db::query_one(
            c,
            "SELECT folder_id, account_id, msg_id FROM mail WHERE id = ?",
            &[db::arg(Some(id.clone()))],
        )?;
        let (folder_id, msg_id) = match row {
            None => (None, None),
            Some(r) => (
                r.get("folderId").and_then(|v| v.as_str()).map(|s| s.to_string()),
                r.get("msgId").and_then(|v| v.as_str()).map(|s| s.to_string()),
            ),
        };
        if let (Some(mid), Some(_)) = (msg_id, folder_id.as_ref()) {
            // 先记墓碑：同步按 msg_id 查重，没有墓碑会把同一封邮件重新拉回来
            let account = db::query_one(
                c,
                "SELECT account_id FROM mail WHERE id = ?",
                &[db::arg(Some(id.clone()))],
            )?
            .and_then(|r| r.get("accountId").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();
            db::exec(
                c,
                "INSERT OR REPLACE INTO mail_deleted (account_id, msg_id, deleted_at) VALUES (?,?,?)",
                &[db::arg(Some(account)), db::arg(Some(mid)), db::argi(Some(db::now_ms()))],
            )?;
        }
        db::exec(c, "DELETE FROM mail WHERE id = ?", &[db::arg(Some(id))])?;
        recount_folder(c, folder_id.as_deref())?;
        Ok(json!(true))
    })
}

fn rules(conn: &Connection) -> Result<Value, ApiError> {
    let rows = db::query(conn, "SELECT * FROM mail_rule ORDER BY priority DESC, rowid ASC", &[])?;
    Ok(Value::Array(
        rows.into_iter()
            .map(|mut r| {
                r["conditions"] = parse_array(r.get("conditions").unwrap_or(&Value::Null));
                r["actions"] = parse_array(r.get("actions").unwrap_or(&Value::Null));
                r
            })
            .collect(),
    ))
}

fn save_rule(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    db::with_tx(conn, |c| {
        let id = p
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| db::uid("rule"));
        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("未命名规则").to_string();
        let priority = p.get("priority").and_then(|v| v.as_i64()).unwrap_or(0);
        let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
        let conditions = p.get("conditions").cloned().unwrap_or_else(|| json!([]));
        let actions = p.get("actions").cloned().unwrap_or_else(|| json!([]));
        let cond_s = if conditions.is_array() { conditions.to_string() } else { "[]".to_string() };
        let act_s = if actions.is_array() { actions.to_string() } else { "[]".to_string() };
        let exists = db::query_one(c, "SELECT id FROM mail_rule WHERE id = ?", &[db::arg(Some(id.clone()))])?.is_some();
        if exists {
            db::exec(
                c,
                "UPDATE mail_rule SET name = ?,priority = ?,enabled = ?,conditions = ?,actions = ? WHERE id = ?",
                &[
                    db::arg(Some(name)),
                    db::argi(Some(priority)),
                    db::argi(Some(if enabled { 1 } else { 0 })),
                    db::arg(Some(cond_s)),
                    db::arg(Some(act_s)),
                    db::arg(Some(id.clone())),
                ],
            )?;
        } else {
            db::exec(
                c,
                "INSERT INTO mail_rule (id,name,priority,enabled,conditions,actions) VALUES (?,?,?,?,?,?)",
                &[
                    db::arg(Some(id.clone())),
                    db::arg(Some(name)),
                    db::argi(Some(priority)),
                    db::argi(Some(if enabled { 1 } else { 0 })),
                    db::arg(Some(cond_s)),
                    db::arg(Some(act_s)),
                ],
            )?;
        }
        let mut row = db::query_one(c, "SELECT * FROM mail_rule WHERE id = ?", &[db::arg(Some(id.clone()))])?
            .ok_or_else(|| ApiError::not_found("mail_rule"))?;
        row["conditions"] = parse_array(row.get("conditions").unwrap_or(&Value::Null));
        row["actions"] = parse_array(row.get("actions").unwrap_or(&Value::Null));
        Ok(row)
    })
}

fn to_todo_info(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = opt_id(p);
    match db::query_one(
        conn,
        "SELECT from_name,from_addr,subject,body_text FROM mail WHERE id = ?",
        &[db::arg(Some(id))],
    )? {
        None => Ok(Value::Null),
        Some(r) => {
            let from_name = r.get("fromName").and_then(|v| v.as_str()).unwrap_or("");
            let from_addr = r.get("fromAddr").and_then(|v| v.as_str()).unwrap_or("");
            let from = if from_name.is_empty() {
                from_addr.to_string()
            } else {
                format!("{} <{}>", from_name, from_addr)
            };
            Ok(json!({
                "title": r.get("subject").and_then(|v| v.as_str()).unwrap_or("(无主题)"),
                "from": from,
                "body": r.get("bodyText").and_then(|v| v.as_str()).unwrap_or(""),
            }))
        }
    }
}

/// 侧栏角标用的未读计数：只返回数字，不把 body_html / body_text 这类正文通过 IPC 拉一遍。
/// 口径与托盘 counts()、首页邮件卡一致：只数**启用账户的收件箱**（kind = 'inbox'）。
/// 已发送/草稿/垃圾箱里的 read = 0 不算未读邮件——别的设备发出的邮件同步进「已发送」常是未读，
/// 若按全表 read = 0 数，托盘会比首页卡片多出几封，两个数字永远对不上。
fn unread_count(conn: &Connection) -> Result<Value, ApiError> {
    Ok(json!(db::scalar_i64(
        conn,
        "SELECT COUNT(*) FROM mail m JOIN mail_folder fo ON fo.id = m.folder_id \
         WHERE m.read = 0 AND fo.kind = 'inbox' \
         AND m.account_id IN (SELECT id FROM mail_account WHERE enabled = 1)",
        &[],
    )?))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "accounts" => accounts(conn),
        "folders" => folders(conn, p),
        "list" => list(conn, p),
        "unreadCount" => unread_count(conn),
        "read" => read(conn, p),
        "markRead" => mark(conn, p, false),
        "markUnread" => mark(conn, p, true),
        "toggleStar" => toggle_star(conn, p),
        "remove" => remove(conn, p),
        "rules" => rules(conn),
        "saveRule" => save_rule(conn, p),
        "toTodoInfo" => to_todo_info(conn, p),
        "sync" | "send" | "addAccount" | "updateAccount" | "removeAccount" | "testAccount"
        | "revealSecret" | "saveDraft" => crate::mail_net::handle(conn, method, p),
        other => Err(ApiError::not_migrated(&format!("mail:{}", other))),
    }
}
