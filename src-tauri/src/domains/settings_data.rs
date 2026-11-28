// 设置域 · 数据管理：本地存储统计、备份/恢复、导出与清理。
//
// 对照 electron/services/settings.cjs 的同名方法。两点差异：
// 1. 加密备份用本项目自己的信封格式（见 crate::crypto）：AES-256-GCM + PBKDF2-HMAC-SHA256，
//    只认新格式；Electron 1.0.x 的旧加密包明确报错，不做半成品恢复。
// 2. 备份必须保留原始 snake_case 列名：恢复时是按列名拼 INSERT 的，db::query 会把键
//    转成驼峰，因此这里自己读 column_names()，不走 db::query。
use crate::db::{self, ApiError};
use crate::util;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// 备份魔数，与 Electron 版共用同一个值，两版之间可以互相恢复。
const MAGIC: &str = "EFFICIENCY-BACKUP-1";

/// 备份包含的业务表（按外键顺序插入，删除时反向）。顺序不要改，否则恢复会踩外键。
const TABLES: &[&str] = &[
    "todo_list",
    "todo",
    "todo_subtask",
    "project_plan",
    "schedule_calendar",
    "schedule",
    "schedule_exception",
    "pomodoro_session",
    "pomodoro_state",
    "weather_city",
    "weather_cache",
    "feed_group",
    "feed_source",
    "feed_item",
    "mail_account",
    "mail_folder",
    "mail",
    "mail_rule",
    "mail_attachment",
    "notification",
    "app_setting",
];

/// 存储分段的固定 key/文案/颜色，渲染层直接照着画图例。
const SEGMENTS: &[(&str, &str, &str)] = &[
    ("schedule", "日程", "#2563eb"),
    ("todo", "待办", "#16a34a"),
    ("mail", "邮件缓存", "#c2410c"),
    ("feed", "文章缓存", "#a855f7"),
    ("attachment", "附件", "#94a3b8"),
];

const DAY_MS: i64 = 86_400_000;

/// 数据库里的值 → JSON。BLOB 目前 schema 里没有；真出现时编成 Base64，
/// 至少不会把二进制当 UTF-8 读成乱码。
fn raw_value(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
        ValueRef::Blob(b) => Value::String(STANDARD.encode(b)),
    }
}

/// 逐行读原始列名（snake_case）的通用查询：dump 与 mbox 都要原样字段。
fn read_raw(conn: &Connection, sql: &str) -> Result<Vec<Map<String, Value>>, ApiError> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut obj = Map::new();
        for (i, name) in names.iter().enumerate() {
            obj.insert(name.clone(), raw_value(row.get_ref(i)?));
        }
        out.push(obj);
    }
    Ok(out)
}

/// 读 app_setting 里的某个 JSON 段；解析失败时按原始字符串返回，与 Electron 版一致。
fn get_setting(conn: &Connection, key: &str) -> Value {
    let Ok(row) = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[json!(key)]) else {
        return Value::Null;
    };
    let raw = row.and_then(|r| r.get("value").cloned()).unwrap_or(Value::Null);
    match raw {
        Value::String(s) => serde_json::from_str::<Value>(&s).unwrap_or(Value::String(s)),
        other => other,
    }
}

fn set_setting(conn: &Connection, key: &str, v: &Value) -> Result<(), ApiError> {
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)",
        &[json!(key), json!(serde_json::to_string(v).unwrap_or_default())],
    )?;
    Ok(())
}

/// 操作日志：数据管理类的动作都要留痕，出问题时能对上是谁在什么时候做的。
fn log_op(conn: &Connection, action: &str, detail: &str) -> Result<(), ApiError> {
    db::exec(
        conn,
        "INSERT INTO operation_log (action, detail, created_at) VALUES (?,?,?)",
        &[json!(action), json!(detail), json!(db::now_ms())],
    )?;
    Ok(())
}

/// 本机相对 UTC 的偏移（分钟）。借 SQLite 的 localtime 求差，和 JS Date 用的是同一来源，
/// 比在 Windows 上调时区 API 省事，也不会因为改系统时区后缓存过期。
fn local_offset_min(conn: &Connection) -> i64 {
    db::scalar_i64(
        conn,
        "SELECT CAST(ROUND((julianday('now','localtime') - julianday('now')) * 1440.0) AS INTEGER)",
        &[],
    )
    .unwrap_or(0)
}

/// 时间戳 → 本地 (年, 月, 日, 时, 分, 秒)，与 Electron 的 new Date() 取字段等价。
fn local_parts(ms: i64, off_min: i64) -> (i64, i64, i64, i64, i64, i64) {
    let local = ms + off_min * 60_000;
    let days = local.div_euclid(DAY_MS);
    let rem = local.rem_euclid(DAY_MS);
    let (y, m, d) = util::civil_from_days(days);
    (y, m, d, rem / 3_600_000, (rem / 60_000) % 60, (rem / 1_000) % 60)
}

/// 文件名用的 YYYYMMDD-HHMMSS（本地时间）。
fn stamp(ms: i64, off_min: i64) -> String {
    let (y, m, d, hh, mm, ss) = local_parts(ms, off_min);
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", y, m, d, hh, mm, ss)
}

/// 全量转储：业务表逐表 SELECT *，原样保留列名；表不存在（旧迁移删过）时按空表处理，
/// 不让一份备份因为有张老表就读不出来。
fn dump(conn: &Connection) -> Result<Value, ApiError> {
    let mut tables = Map::new();
    let mut counts = Map::new();
    for t in TABLES.iter().copied() {
        let rows = read_raw(conn, &format!("SELECT * FROM {}", t)).unwrap_or_default();
        counts.insert(t.to_string(), json!(rows.len()));
        tables.insert(t.to_string(), Value::Array(rows.into_iter().map(Value::Object).collect()));
    }
    Ok(json!({
        "magic": MAGIC,
        "version": 1,
        "at": db::now_ms(),
        "tables": tables,
        "counts": counts,
    }))
}

/// 备份目录优先级：调用方指定 dir > 设置里的 backup.path > <data_dir>/backups。
/// 建目录失败不在这里报错（storage 只做展示），真正写文件时再抛。
fn backup_dir(conn: &Connection, data_dir: &Path, p: Option<&Value>) -> PathBuf {
    let from_param = p.and_then(|v| db::s(v, "dir")).filter(|s| !s.is_empty());
    let dir = match from_param {
        Some(d) => PathBuf::from(d),
        None => {
            let cfg = get_setting(conn, "backup");
            match cfg.get("path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                Some(d) => PathBuf::from(d),
                None => data_dir.join("backups"),
            }
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

// ---------- 存储统计 ----------

/// 本地存储用量：库文件 + 附件，按五个业务分段估算。
/// 公式照抄 Electron 版（行数×估算字节 + 正文字符数），目的是同一份数据在两版界面上
/// 显示的量级一致；它不是精确的页/索引占用，只用来给用户一个大概的分布。
fn storage(conn: &Connection, data_dir: &Path, db_file: &Path) -> Result<Value, ApiError> {
    let schedule_rows = db::scalar_i64(conn, "SELECT COUNT(*) FROM schedule", &[])?
        + db::scalar_i64(conn, "SELECT COUNT(*) FROM schedule_exception", &[])?;
    let todo_rows = db::scalar_i64(conn, "SELECT COUNT(*) FROM todo", &[])?
        + db::scalar_i64(conn, "SELECT COUNT(*) FROM todo_subtask", &[])?;
    let plan_rows = db::scalar_i64(conn, "SELECT COUNT(*) FROM project_plan", &[])?;
    let mail_text = db::scalar_i64(
        conn,
        "SELECT COALESCE(SUM(length(coalesce(body_html,''))+length(coalesce(body_text,''))\
         +length(coalesce(snippet,''))+length(coalesce(subject,''))),0) FROM mail",
        &[],
    )?;
    let feed_text = db::scalar_i64(
        conn,
        "SELECT COALESCE(SUM(length(coalesce(content,''))+length(coalesce(summary,''))\
         +length(coalesce(title,''))),0) FROM feed_item",
        &[],
    )?;
    let mail_rows = db::scalar_i64(conn, "SELECT COUNT(*) FROM mail", &[])?;
    let attach_rows = db::scalar_i64(conn, "SELECT COUNT(*) FROM mail_attachment", &[])?;
    // 附件只认 size 列：Rust 版不去 stat 磁盘上的 local_path，少一次 I/O，
    // 代价是外部删过附件文件后这里的数偏大（Electron 会优先取磁盘实际大小）。
    let attach_bytes =
        db::scalar_i64(conn, "SELECT COALESCE(SUM(COALESCE(size,0)),0) FROM mail_attachment", &[])?;

    let seg_values = [
        schedule_rows.saturating_mul(420),
        todo_rows.saturating_mul(360).saturating_add(plan_rows.saturating_mul(320)),
        mail_text.saturating_add(mail_rows.saturating_mul(220)),
        feed_text,
        attach_bytes.saturating_add(attach_rows.saturating_mul(512)),
    ];
    let mut segments: Vec<Value> = Vec::with_capacity(SEGMENTS.len() + 1);
    for (i, &(key, label, color)) in SEGMENTS.iter().enumerate() {
        segments.push(json!({
            "key": key, "label": label, "color": color,
            "bytes": seg_values[i].max(0),
        }));
    }
    let attachment_bytes = seg_values[4].max(0);
    // 库文件里还有索引、页头与系统表。注意附件段在库外，不能从库大小里扣，
    // 否则会被扣两次、各段之和也对不上 totalBytes（Electron 版同样只扣前四段）。
    let known_in_db = seg_values[0].max(0) + seg_values[1].max(0) + seg_values[2].max(0) + seg_values[3].max(0);
    let db_bytes = std::fs::metadata(db_file).map(|m| m.len() as i64).unwrap_or(0);
    segments.push(json!({
        "key": "system", "label": "系统与索引", "color": "#cbd5e1",
        "bytes": (db_bytes - known_in_db).max(0),
    }));

    let last_backup_at = get_setting(conn, "backup")
        .get("lastAt")
        .and_then(|v| v.as_i64())
        .filter(|v| *v != 0);
    // 这里的计数是「条目数」，与估算用量用的行数（含子任务/例外）不是一回事，单独查一次
    let todo_count = db::scalar_i64(conn, "SELECT COUNT(*) FROM todo", &[])?;
    let schedule_count = db::scalar_i64(conn, "SELECT COUNT(*) FROM schedule", &[])?;
    let feed_count = db::scalar_i64(conn, "SELECT COUNT(*) FROM feed_item", &[])?;
    let city_count = db::scalar_i64(conn, "SELECT COUNT(*) FROM weather_city", &[])?;
    let notify_count = db::scalar_i64(conn, "SELECT COUNT(*) FROM notification", &[])?;
    let counts = json!({
        "todo": todo_count,
        "schedule": schedule_count,
        "mail": mail_rows,
        "feed": feed_count,
        "city": city_count,
        "notification": notify_count,
    });
    Ok(json!({
        "dbFile": db_file.to_string_lossy(),
        "dbBytes": db_bytes,
        "attachmentBytes": attachment_bytes,
        "totalBytes": db_bytes + attachment_bytes,
        "segments": segments,
        "counts": counts,
        "backupDir": backup_dir(conn, data_dir, None).to_string_lossy(),
        "lastBackupAt": last_backup_at,
    }))
}

// ---------- 备份 / 列表 ----------

fn backup(conn: &Connection, data_dir: &Path, p: &Value) -> Result<Value, ApiError> {
    // 带密码 = 用户明确要加密；不带密码就写明文（恢复前的自动快照走这条路，不能被拦）。
    let password = db::s(p, "password").unwrap_or_default();
    let dir = backup_dir(conn, data_dir, Some(p));
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("BACKUP_DIR_FAILED", e.to_string()))?;
    let mut plain = dump(conn)?;
    if let Some(obj) = plain.as_object_mut() {
        // 明文包里也写 encrypted:false，备份列表不用打开文件就能标出来。
        obj.insert("encrypted".to_string(), json!(false));
    }
    let text = serde_json::to_string(&plain)
        .map_err(|e| ApiError::new("BACKUP_DUMP_FAILED", e.to_string()))?;
    let (body, encrypted) = if password.is_empty() {
        (text, false)
    } else {
        let sealed = crate::crypto::seal(&text, &password)?;
        let out = serde_json::to_string(&sealed)
            .map_err(|e| ApiError::new("BACKUP_DUMP_FAILED", e.to_string()))?;
        (out, true)
    };
    let now = db::now_ms();
    let off = local_offset_min(conn);
    // 同一秒内可能连续备份（恢复前的自动快照就紧挨着用户手动点的备份），
    // 补毫秒后三位与冲突序号，避免两份备份互相覆盖。
    let base = format!("something-backup-{}-{:03}", stamp(now, off), now % 1_000);
    let mut target = dir.join(format!("{}.json", base));
    let mut seq = 1;
    while target.exists() {
        target = dir.join(format!("{}-{}.json", base, seq));
        seq += 1;
    }
    std::fs::write(&target, body.as_bytes())
        .map_err(|e| ApiError::new("BACKUP_WRITE_FAILED", e.to_string()))?;
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    let path_text = target.to_string_lossy().to_string();

    // 读-改-写 backup 段：只覆盖 lastAt/lastFile，auto/freq/keep/path 这些用户设置不能丢。
    let mut cfg = get_setting(conn, "backup");
    if !cfg.is_object() {
        cfg = json!({});
    }
    if let Some(obj) = cfg.as_object_mut() {
        obj.insert("lastAt".to_string(), json!(now));
        obj.insert("lastFile".to_string(), json!(path_text.clone()));
    }
    set_setting(conn, "backup", &cfg)?;
    log_op(conn, "settings.backup", &name)?;
    // 「保留份数」只删本应用自己命名的备份，且永远放过刚写的这份：
    // 用户可能把备份目录指到别处，误删别人的文件是不可接受的。
    let keep = cfg.get("keep").and_then(|v| v.as_i64()).unwrap_or(10);
    let pruned = prune(&dir, keep, Some(&target));
    Ok(json!({
        "path": path_text,
        "name": name,
        "bytes": body.len(),
        "encrypted": encrypted,
        "at": now,
        "pruned": pruned,
    }))
}

fn backups(conn: &Connection, data_dir: &Path) -> Result<Value, ApiError> {
    let dir = backup_dir(conn, data_dir, None);
    let mut files: Vec<(i64, Value)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            // 只认本程序生成的备份；backup/ 目录里还可能有迁移前的 toolkit-vN-*.db。
            // 兼容老的 efficiency- 前缀，方便从 Electron 版一路升上来的用户。
            let ours = name.starts_with("something-backup-") || name.starts_with("efficiency-backup-");
            if !ours || !name.ends_with(".json") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            // 只看文件头就知道是不是加密包，不用整份读进来。
            let mut head = String::new();
            if let Ok(mut f) = std::fs::File::open(entry.path()) {
                use std::io::Read;
                let mut buf = [0u8; 512];
                if let Ok(n) = f.read(&mut buf) {
                    head = String::from_utf8_lossy(&buf[..n]).to_string();
                }
            }
            let encrypted = head.contains(crate::crypto::MAGIC) || head.contains("\"encrypted\": true");
            files.push((
                at,
                json!({
                    "path": entry.path().to_string_lossy(),
                    "name": name,
                    "bytes": meta.len(),
                    "at": at,
                    "encrypted": encrypted,
                }),
            ));
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let list: Vec<Value> = files.into_iter().take(50).map(|(_, v)| v).collect();
    Ok(json!({ "dir": dir.to_string_lossy(), "files": list }))
}

// ---------- 恢复 ----------

/// 列名来自备份文件本身，统一加双引号：旧备份里可能撞上 key/order 这类 SQL 关键字。
fn quote_ident(raw: &str) -> String {
    format!("\"{}\"", raw.replace('"', "\"\""))
}

fn restore(conn: &Connection, data_dir: &Path, p: &Value) -> Result<Value, ApiError> {
    // 两种来源：渲染层从文件选择器拿到文本直接传 text，或主进程按路径读文件。
    let text = match db::s(p, "text").filter(|s| !s.is_empty()) {
        Some(t) => t,
        None => match db::s(p, "path").filter(|s| !s.is_empty()) {
            Some(path) => std::fs::read_to_string(&path)
                .map_err(|e| ApiError::new("BACKUP_READ_FAILED", e.to_string()))?,
            None => return Err(ApiError::invalid("BACKUP_SOURCE_REQUIRED")),
        },
    };
    let mut data: Value =
        serde_json::from_str(&text).map_err(|_| ApiError::invalid("BACKUP_INVALID_JSON"))?;
    // 加密包先解包成明文 JSON，再走同一套恢复流程。
    if crate::crypto::is_encrypted(&data) {
        let password = db::s(p, "password").unwrap_or_default();
        let plain = crate::crypto::open(&data, &password)?;
        data = serde_json::from_str(&plain)
            .map_err(|_| ApiError::invalid("BACKUP_INVALID_JSON"))?;
    } else if crate::crypto::looks_encrypted(&data) {
        // 旧版（Electron 1.0.x）的加密包：格式已不再支持，直接说清楚，别假装能恢复。
        return Err(ApiError::new(
            "BACKUP_ENCRYPTED_OUTDATED",
            "这是旧版加密备份，已不再支持；请用旧版导出明文后再导入。".to_string(),
        ));
    }
    let magic = data.get("magic").and_then(|v| v.as_str()).unwrap_or_default();
    if magic != MAGIC || !data.get("tables").map(|v| v.is_object()).unwrap_or(false) {
        return Err(ApiError::invalid("BACKUP_INVALID_FORMAT"));
    }
    // 覆盖前先拍当前数据快照：恢复本身出错时至少还有一份可回退的本机文件。
    // 快照必须在事务外写，否则会跟接下来的 DELETE app_setting 互相打架。
    let snap = backup(conn, data_dir, &json!({}))?;
    let snapshot = db::s(&snap, "path").unwrap_or_default();
    let restored = db::with_tx(conn, |tx| {
        // 全量恢复是按表整批灌数据，父子顺序（如 todo.schedule_id → schedule.id）不可能天然满足，
        // 所以在事务内把外键检查推迟到 COMMIT：到那时所有表都填完了，唯一会失败的是数据本身就悬空。
        let _ = db::exec(tx, "PRAGMA defer_foreign_keys = ON", &[]);
        for t in TABLES.iter().rev() {
            let _ = db::exec(tx, &format!("DELETE FROM {}", t), &[]);
        }
        let empty = Map::new();
        let tables = data.get("tables").and_then(|v| v.as_object()).unwrap_or(&empty);
        let mut counts = Map::new();
        for t in TABLES.iter().copied() {
            let list = tables.get(t).and_then(|v| v.as_array()).cloned().unwrap_or_default();
            // 列名取第一行的键：同一张表各行列集必须一致，不一致的备份本来也恢复不进去
            let cols: Vec<String> = list
                .first()
                .and_then(|r| r.as_object())
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default();
            if list.is_empty() || cols.is_empty() {
                counts.insert(t.to_string(), json!(0));
                continue;
            }
            let names: Vec<String> = cols.iter().map(|c| quote_ident(c)).collect();
            let marks = vec!["?"; cols.len()].join(",");
            let sql = format!("INSERT OR REPLACE INTO {} ({}) VALUES ({})", t, names.join(","), marks);
            for row in &list {
                let params: Vec<Value> =
                    cols.iter().map(|c| row.get(c).cloned().unwrap_or(Value::Null)).collect();
                db::exec(tx, &sql, &params)?;
            }
            counts.insert(t.to_string(), json!(list.len()));
        }
        log_op(tx, "settings.restore", &format!("restored={}", counts.len()))?;
        Ok(Value::Object(counts))
    })?;
    Ok(json!({ "restored": restored, "snapshot": snapshot, "at": db::now_ms() }))
}

// ---------- 导出 ----------

/// 子域返回的导出文本可能是裸字符串，也可能包在 {data}/{text} 里；两种都接，
/// 免得 feed/schedule 的实现风格不同时这里还要跟着改。
fn text_payload(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => ["data", "text", "content", "opml"]
            .iter()
            .find_map(|k| o.get(*k).and_then(|x| x.as_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| v.to_string()),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// 把 HTML 标签换成单个空格；没闭合的尖括号按原文保留，与 Electron 的 /<[^>]+>/g 同义。
fn strip_tags(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel) = raw[i..].find('>') {
                out.push(' ');
                i += rel + 1;
                continue;
            }
        }
        // 按字符推进，避免切在多字节 UTF-8 序列中间
        let ch = raw[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// mail 表 → mbox 文本，格式与 Electron 版逐字段对齐，导出的文件两版可互换。
fn mbox(conn: &Connection) -> Result<String, ApiError> {
    let rows = read_raw(conn, "SELECT * FROM mail ORDER BY sent_at ASC")?;
    let mut parts: Vec<String> = Vec::with_capacity(rows.len());
    for m in rows {
        let field =
            |k: &str| -> String { m.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string() };
        let sent = m
            .get("sent_at")
            .and_then(|v| v.as_i64())
            .filter(|v| *v != 0)
            .unwrap_or_else(db::now_ms);
        let date = util::http_date(sent);
        // 优先纯文本正文；没有就把 HTML 标签换成空格，别让 mbox 里全是标记
        let text = field("body_text");
        let body = if text.is_empty() { strip_tags(&field("body_html")) } else { text };
        let from_addr = field("from_addr");
        let from_addr = if from_addr.is_empty() { "unknown@local".to_string() } else { from_addr };
        parts.push(format!(
            "From {} {}\nFrom: {} <{}>\nTo: {}\nSubject: {}\nDate: {}\n\
             Content-Type: text/plain; charset=utf-8\n\n{}\n",
            from_addr,
            date,
            field("from_name"),
            field("from_addr"),
            field("to_addrs"),
            field("subject"),
            date,
            body
        ));
    }
    Ok(parts.join("\n"))
}

fn export_data(conn: &Connection, data_dir: &Path, p: &Value) -> Result<Value, ApiError> {
    let kind = db::s(p, "kind")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "json".to_string());
    let tag = stamp(db::now_ms(), local_offset_min(conn));
    let (name, body) = match kind.as_str() {
        "json" => (
            format!("something-data-{}.json", tag),
            serde_json::to_string(&dump(conn)?)
                .map_err(|e| ApiError::new("EXPORT_DUMP_FAILED", e.to_string()))?,
        ),
        // 日程导出直接复用 schedule 域的 ICS 生成，别再写一份格式逻辑
        "ics" => {
            let v = crate::domains::schedule::handle(conn, "exportICS", &json!({}))?;
            (format!("schedule-{}.ics", tag), text_payload(&v))
        }
        "opml" => {
            let v = crate::domains::feed::handle(conn, "exportOPML", &json!({}))?;
            (format!("feeds-{}.opml", tag), text_payload(&v))
        }
        // 邮件没有独立导出分支，拼成 mbox；扩展名沿用 Electron 版的 .mbox
        "eml" => (format!("mail-{}.mbox", tag), mbox(conn)?),
        _ => return Err(ApiError::invalid("EXPORT_KIND_UNKNOWN")),
    };
    let dir = data_dir.join("exports");
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("EXPORT_DIR_FAILED", e.to_string()))?;
    let target = dir.join(&name);
    std::fs::write(&target, body.as_bytes())
        .map_err(|e| ApiError::new("EXPORT_WRITE_FAILED", e.to_string()))?;
    log_op(conn, "settings.export", &format!("{} {}", kind, name))?;
    Ok(json!({
        "path": target.to_string_lossy(),
        "name": name,
        "bytes": body.len(),
        "kind": kind,
    }))
}

// ---------- 清理 ----------

/// 清缓存：天气缓存全清；已读且未收藏/未稍后读的正文置空（保留索引行，列表还能显示）。
fn clear_cache(conn: &Connection) -> Result<Value, ApiError> {
    db::with_tx(conn, |tx| {
        let weather = db::exec(tx, "DELETE FROM weather_cache", &[])?;
        let feed = db::exec(
            tx,
            "UPDATE feed_item SET content = NULL \
             WHERE read = 1 AND starred = 0 AND read_later = 0 AND content IS NOT NULL",
            &[],
        )?;
        let mail = db::exec(
            tx,
            "UPDATE mail SET body_html = NULL, body_text = NULL \
             WHERE read = 1 AND starred = 0 AND (body_html IS NOT NULL OR body_text IS NOT NULL)",
            &[],
        )?;
        log_op(
            tx,
            "settings.clearCache",
            &format!("weather={} feed={} mail={}", weather, feed, mail),
        )?;
        Ok(json!({ "weather": weather, "feed": feed, "mail": mail }))
    })
}

/// 清回收站：待办是硬删除，没有回收站表，这里清「已取消」任务与「已删除」清单。
fn clear_trash(conn: &Connection) -> Result<Value, ApiError> {
    db::with_tx(conn, |tx| {
        let todos = db::exec(tx, "DELETE FROM todo WHERE status = '取消'", &[])?;
        let lists = db::exec(tx, "DELETE FROM todo_list WHERE deleted_at IS NOT NULL", &[])?;
        log_op(tx, "settings.clearTrash", &format!("todos={} lists={}", todos, lists))?;
        Ok(json!({ "todos": todos, "lists": lists }))
    })
}

/// 重置全部数据：清空所有业务表（app_setting 也在内，设置随之回默认值）。
fn reset_all(conn: &Connection) -> Result<Value, ApiError> {
    let ok = db::with_tx(conn, |tx| {
        for t in TABLES.iter().rev() {
            // 表可能已经被旧迁移删掉，跳过即可，不让一次重置半途失败
            let _ = db::exec(tx, &format!("DELETE FROM {}", t), &[]);
        }
        log_op(tx, "settings.resetAll", "")?;
        Ok(true)
    })?;
    // VACUUM 必须在事务提交后执行；只回收文件空间，失败不影响重置本身
    let _ = conn.execute_batch("VACUUM");
    // WAL 模式下光 VACUUM 文件大小不会变，顺手把 WAL 截断（与 Electron 版一致）
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
    Ok(json!(ok))
}

/// 备份文件名判定：只认本应用写的那两种前缀，避免把用户放进同目录的其它 json 当成备份。
fn is_backup_name(name: &str) -> bool {
    name.starts_with("something-backup-") || name.starts_with("efficiency-backup-")
}

/// 只删本应用生成的备份文件名，按修改时间倒序保留 keep 份；protect 指向刚写的那份，永不删。
fn prune(dir: &Path, keep: i64, protect: Option<&Path>) -> Vec<String> {
    let max = keep.clamp(1, 100) as usize;
    let mut files: Vec<(std::path::PathBuf, std::time::SystemTime)> = Vec::new();
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    for ent in rd.flatten() {
        let path = ent.path();
        let name = match path.file_name().and_then(|s| s.to_str()) {
            Some(n) => n,
            None => continue,
        };
        if !is_backup_name(name) {
            continue;
        }
        let at = ent.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        files.push((path, at));
    }
    files.sort_by(|a, b| b.1.cmp(&a.1));
    let mut removed = Vec::new();
    // 刚写的那份也算一份：keep=3 时目录里就应剩 3 个（含新的），只是它永远不会被删
    for (i, (path, _)) in files.into_iter().enumerate() {
        if i < max {
            continue;
        }
        if let Some(p) = protect {
            if path == p {
                continue;
            }
        }
        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
            if std::fs::remove_file(&path).is_ok() {
                removed.push(name.to_string());
            }
        }
    }
    removed
}

/// 「每天 / 每周」按上次备份时间判断是否到期；「每次退出」只在退出时触发。
/// 与 Electron 版一致：加密备份不做自动（后台拿不到密码），跳过并说明原因。
pub fn auto_backup_if_due(conn: &Connection, data_dir: &Path, source: &str) -> Value {
    let cfg = get_setting(conn, "backup");
    let enabled = cfg.get("auto").and_then(|v| v.as_bool()).unwrap_or(true);
    if !enabled {
        return json!({ "skipped": "disabled" });
    }
    let freq = cfg.get("freq").and_then(|v| v.as_str()).unwrap_or("每天");
    if freq == "每次退出" {
        if source != "quit" {
            return json!({ "skipped": "quit-only" });
        }
    } else {
        if source == "quit" {
            return json!({ "skipped": "not-quit-mode" });
        }
        let span: i64 = if freq == "每周" { 7 * 24 * 3_600_000 } else { 24 * 3_600_000 };
        let last = cfg.get("lastAt").and_then(|v| v.as_i64()).unwrap_or(0);
        if last > 0 && db::now_ms() - last < span {
            return json!({ "skipped": "not-due" });
        }
    }
    if cfg.get("encrypted").and_then(|v| v.as_bool()).unwrap_or(false) {
        return json!({ "skipped": "encrypted" });
    }
    match backup(conn, data_dir, &json!({})) {
        Ok(created) => {
            let name = created.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let detail = format!("{} {}", source, name);
            let _ = log_op(conn, "settings.backup.auto", &detail);
            json!({ "created": created, "source": source })
        }
        Err(e) => json!({ "error": e.message }),
    }
}

// ---------- 入口 ----------

/// 供上层分派判断：命中这八个方法名才交给本模块，避免 settings::handle 里堆长 match。
pub fn is_data_method(method: &str) -> bool {
    matches!(
        method,
        "storage" | "backup" | "backups" | "restore" | "exportData" | "clearCache" | "clearTrash" | "resetAll"
    )
}

/// conn 已由上层加锁，这里只借用；data_dir 是 <userData>，db_file 是 <data_dir>/toolkit.db。
pub fn handle(
    conn: &Connection,
    data_dir: &Path,
    db_file: &Path,
    method: &str,
    p: &Value,
) -> Result<Value, ApiError> {
    match method {
        "storage" => storage(conn, data_dir, db_file),
        "backup" => backup(conn, data_dir, p),
        "backups" => backups(conn, data_dir),
        "restore" => restore(conn, data_dir, p),
        "exportData" => export_data(conn, data_dir, p),
        "clearCache" => clear_cache(conn),
        "clearTrash" => clear_trash(conn),
        "resetAll" => reset_all(conn),
        other => Err(ApiError::not_migrated(&format!("settings:{}", other))),
    }
}
