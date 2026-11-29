// SQLite 连接、迁移与行/参数转换。
//
// 与 Electron 版保持同一套约定：
// - 库文件仍是 %APPDATA%\Something\toolkit.db，schema 由 migrations/ 顺序决定（当前 18 个）；
// - 列名统一转驼峰返回，名下划线在渲染层是 camelCase；
// - 0/1 的布尔列按 Electron 版的字段表还原成 true/false。
use rusqlite::types::{Value as SqValue, ValueRef};
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const MIGRATIONS: &[&str] = &[
    include_str!("../../migrations/001_init.sql"),
    include_str!("../../migrations/002_pomodoro_state.sql"),
    include_str!("../../migrations/003_todo_extra.sql"),
    include_str!("../../migrations/004_weather_city_geo.sql"),
    include_str!("../../migrations/005_feed_item_html.sql"),
    include_str!("../../migrations/006_clear_scraped_html.sql"),
    include_str!("../../migrations/007_default_owner.sql"),
    include_str!("../../migrations/008_rename_default_list.sql"),
    include_str!("../../migrations/009_feed_group_default.sql"),
    include_str!("../../migrations/010_default_owner_backfill.sql"),
    include_str!("../../migrations/011_parcel_provider.sql"),
    include_str!("../../migrations/012_project_plan.sql"),
    include_str!("../../migrations/013_feed_fulltext.sql"),
    include_str!("../../migrations/014_sync_tombstone.sql"),
    include_str!("../../migrations/015_drop_parcel.sql"),
    include_str!("../../migrations/016_drop_parcel_rest.sql"),
    include_str!("../../migrations/017_project.sql"),
    include_str!("../../migrations/018_project_tags_reports.sql"),
    include_str!("../../migrations/019_priority_quadrant.sql"),
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

const MIGRATION_NAMES: &[&str] = &[
    "001_init.sql",
    "002_pomodoro_state.sql",
    "003_todo_extra.sql",
    "004_weather_city_geo.sql",
    "005_feed_item_html.sql",
    "006_clear_scraped_html.sql",
    "007_default_owner.sql",
    "008_rename_default_list.sql",
    "009_feed_group_default.sql",
    "010_default_owner_backfill.sql",
    "011_parcel_provider.sql",
    "012_project_plan.sql",
    "013_feed_fulltext.sql",
    "014_sync_tombstone.sql",
    "015_drop_parcel.sql",
    "016_drop_parcel_rest.sql",
    "017_project.sql",
    "018_project_tags_reports.sql",
    "019_priority_quadrant.sql",
];

/// 统一错误：主进程返回 {ok:false,error:{code,message}}，渲染层按 code 分支。
#[derive(Debug)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        ApiError { code: code.to_string(), message: message.into() }
    }
    pub fn msg(message: impl Into<String>) -> Self {
        ApiError::new("INTERNAL", message)
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        ApiError::new("INVALID_INPUT", message)
    }
    pub fn not_found(what: &str) -> Self {
        ApiError::new(&format!("{}_NOT_FOUND", what.to_uppercase()), format!("{} 不存在", what))
    }
    pub fn not_migrated(what: &str) -> Self {
        ApiError::new("NOT_MIGRATED", format!("{} 尚未迁移到 Tauri 版", what))
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        ApiError::new("DB_ERROR", e.to_string())
    }
}

/// 写事务：与 Electron 版 withTx 等价，失败回滚。
pub fn with_tx<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T, ApiError>) -> Result<T, ApiError> {
    let tx = conn.unchecked_transaction()?;
    match f(&tx) {
        Ok(v) => {
            tx.commit()?;
            Ok(v)
        }
        Err(e) => {
            let _ = tx.rollback();
            Err(e)
        }
    }
}

/// 打开库并按 schema_version 表补齐未执行的 migration（与 Electron 版同一套记账方式）。
pub fn open(path: &Path) -> rusqlite::Result<(Connection, Vec<i64>)> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL);",
    )?;
    let done = applied_versions(&conn)?;
    let mut applied = Vec::new();
    for (i, sql) in MIGRATIONS.iter().enumerate() {
        let ver = (i + 1) as i64;
        if done.contains(&ver) {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_version (version, name, applied_at) VALUES (?, ?, ?)",
            rusqlite::params![ver, MIGRATION_NAMES[i], now_ms()],
        )?;
        tx.commit()?;
        applied.push(ver);
    }
    Ok((conn, applied))
}

pub fn applied_versions(conn: &Connection) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = conn.prepare("SELECT version FROM schema_version ORDER BY version ASC")?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn schema_version(conn: &Connection) -> i64 {
    applied_versions(conn).ok().and_then(|v| v.last().copied()).unwrap_or(0)
}

/// 首启前把旧库备份到 backup/ 下：换代升级只许成功，不许把用户数据改坏。
pub fn backup_if_needed(db_path: &Path) {
    let Ok(meta) = std::fs::metadata(db_path) else { return };
    if meta.len() == 0 {
        return;
    }
    let Some(dir) = db_path.parent() else { return };
    let Ok(conn) = Connection::open(db_path) else { return };
    let ver = schema_version(&conn);
    drop(conn);
    if ver >= SCHEMA_VERSION {
        return;
    }
    let backup_dir = dir.join("backup");
    if std::fs::create_dir_all(&backup_dir).is_err() {
        return;
    }
    let target = backup_dir.join(format!("toolkit-v{}-{}.db", ver, now_ms()));
    let _ = std::fs::copy(db_path, target);
}

pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// 与 Electron 版同形：prefix_ + 20 位十六进制。
pub fn uid(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mixed = nanos ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("{}_{:016x}{:04x}", prefix, mixed, (n as u16) & 0xffff)
}

fn to_sq(v: &Value) -> SqValue {
    match v {
        Value::Null => SqValue::Null,
        Value::Bool(b) => SqValue::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqValue::Integer(i)
            } else {
                SqValue::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => SqValue::Text(s.clone()),
        other => SqValue::Text(other.to_string()),
    }
}

fn from_sq(v: SqValue) -> Value {
    match v {
        SqValue::Null => Value::Null,
        SqValue::Integer(i) => json!(i),
        SqValue::Real(f) => json!(f),
        SqValue::Text(s) => Value::String(s),
        SqValue::Blob(b) => Value::String(String::from_utf8_lossy(&b).to_string()),
    }
}

/// 行内取值：ValueRef 是借用形态，直接映射成 JSON，避免额外 clone。
fn from_ref(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
        ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).to_string()),
    }
}

fn camel_name(raw: &str) -> String {    let mut out = String::with_capacity(raw.len());
    let mut up = false;
    for ch in raw.chars() {
        if ch == '_' {
            up = true;
            continue;
        }
        if up {
            out.extend(ch.to_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

const BOOL_FIELDS: &[&str] = &[
    "done",
    "all_day",
    "enabled",
    "read",
    "starred",
    "important",
    "archived",
    "privacy_masked",
    "has_attach",
    "is_home",
    "is_default",
    "read_later",
];
const BOOL_SUFFIX: &[&str] = &[
    "Visible",
    "Done",
    "Enabled",
    "Read",
    "Starred",
    "Important",
    "Archived",
    "ReadLater",
    "HasAttach",
    "IsHome",
    "IsDefault",
    "AllDay",
];

fn is_bool_col(raw: &str, camel: &str) -> bool {
    BOOL_FIELDS.contains(&raw) || BOOL_SUFFIX.iter().any(|s| camel.ends_with(s))
}

/// 执行查询并把每行转成驼峰 JSON 对象。
pub fn query(conn: &Connection, sql: &str, p: &[Value]) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query(params_from_iter(p.iter().map(to_sq)))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut obj = Map::new();
        for (i, raw) in names.iter().enumerate() {
            let v = from_ref(row.get_ref(i)?);
            let key = camel_name(raw);
            let val = if is_bool_col(raw, &key) {
                json!(match &v {
                    Value::Null => false,
                    Value::Bool(b) => *b,
                    Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
                    _ => false,
                })
            } else {
                v
            };
            obj.insert(key, val);
        }
        out.push(Value::Object(obj));
    }
    Ok(out)
}

pub fn query_one(conn: &Connection, sql: &str, p: &[Value]) -> rusqlite::Result<Option<Value>> {
    Ok(query(conn, sql, p)?.into_iter().next())
}

/// 全库写操作序号：api_call 用它判断「这次调用到底改没改数据」，
/// 改了才向前端广播 data-changed（比按方法名猜哪些是写操作可靠）。
static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn write_seq() -> u64 {
    WRITE_SEQ.load(Ordering::Relaxed)
}

pub fn exec(conn: &Connection, sql: &str, p: &[Value]) -> rusqlite::Result<usize> {
    let n = conn.execute(sql, params_from_iter(p.iter().map(to_sq)))?;
    if n > 0 {
        WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    }
    Ok(n)
}

pub fn scalar_i64(conn: &Connection, sql: &str, p: &[Value]) -> rusqlite::Result<i64> {
    conn.query_row(sql, params_from_iter(p.iter().map(to_sq)), |r| r.get::<_, i64>(0))
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(0),
            other => Err(other),
        })
}

/// 取字段的小工具：兼容驼峰入参与缺省值。
pub fn s(p: &Value, k: &str) -> Option<String> {
    p.get(k).and_then(|v| v.as_str()).map(|v| v.to_string())
}

pub fn i64v(p: &Value, k: &str) -> Option<i64> {
    match p.get(k) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.parse::<i64>().ok(),
        Some(Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

pub fn boolv(p: &Value, k: &str) -> Option<bool> {
    match p.get(k) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => Some(n.as_i64().unwrap_or(0) != 0),
        _ => None,
    }
}

pub fn arg(v: Option<String>) -> Value {
    match v {
        Some(s) => Value::String(s),
        None => Value::Null,
    }
}

pub fn argi(v: Option<i64>) -> Value {
    match v {
        Some(n) => json!(n),
        None => Value::Null,
    }
}

pub fn argb(v: Option<bool>) -> Value {
    match v {
        Some(b) => json!(if b { 1 } else { 0 }),
        None => Value::Null,
    }
}
