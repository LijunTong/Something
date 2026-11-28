// mcp 域：本机 MCP 服务的开关、令牌与状态（服务实现在 src/mcp_server.rs）。
use crate::db::{self, ApiError};
use crate::mcp_server;
use crate::AppState;
use rusqlite::Connection;
use serde_json::{json, Value};

/// 令牌存在应用设置里：只用于本机回环鉴权，不参与云同步。
const TOKEN_KEY: &str = "mcpTokenTauri";

/// 开发版与安装版用不同端口，避免同一台机器上两者抢端口（与 Electron 版一致）。
pub fn default_port() -> u16 {
    if let Ok(raw) = std::env::var("SOMETHING_MCP_PORT") {
        if let Ok(p) = raw.trim().parse::<u16>() {
            if (1024..=65535).contains(&p) {
                return p;
            }
        }
    }
    if cfg!(debug_assertions) {
        3927
    } else {
        3928
    }
}

fn read_setting(conn: &Connection, key: &str) -> Option<Value> {
    let row = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[json!(key)]).ok()??;
    let raw = row.get("value").and_then(|v| v.as_str()).unwrap_or("");
    serde_json::from_str::<Value>(raw).ok()
}

fn write_setting(conn: &Connection, key: &str, value: &Value) -> Result<(), ApiError> {
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)",
        &[json!(key), json!(value.to_string())],
    )?;
    Ok(())
}

fn random_token() -> String {
    // 无 rand 依赖：用时间 + 进程号 + 地址熵做种子，拼出 32 字节十六进制
    let mut seed = String::new();
    seed.push_str(&format!("{}-{}-{}", db::now_ms(), std::process::id(), 0x9e3779b9u64));
    let mut x = 0x2545F4914F6CDD1Du64;
    for (i, b) in seed.bytes().enumerate() {
        x ^= (b as u64).wrapping_mul(0x100000001B3).rotate_left((i % 63) as u32 + 1);
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    }
    let mut out = String::with_capacity(48);
    while out.len() < 48 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push_str(&format!("{:016x}", x));
    }
    out.truncate(48);
    out
}

/// 当前令牌；没有就生成一个写库。
pub fn ensure_token(conn: &Connection) -> Result<String, ApiError> {
    if let Some(v) = read_setting(conn, TOKEN_KEY) {
        if let Some(s) = v.as_str() {
            if !s.is_empty() {
                return Ok(s.to_string());
            }
        }
    }
    let token = random_token();
    write_setting(conn, TOKEN_KEY, &json!(token.clone()))?;
    Ok(token)
}

fn config(conn: &Connection) -> (bool, Option<u16>) {
    let raw = read_setting(conn, "mcp").unwrap_or_else(|| json!({}));
    let enabled = raw.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let port = raw.get("port").and_then(|v| v.as_i64()).filter(|p| (1024..=65535).contains(&*p)).map(|p| p as u16);
    (enabled, port)
}

fn status_value(state: &AppState, conn: &Connection) -> Value {
    let (enabled, configured) = config(conn);
    let token_set = read_setting(conn, TOKEN_KEY).and_then(|v| v.as_str().map(|s| !s.is_empty())).unwrap_or(false);
    let port = configured.unwrap_or_else(default_port);
    let mut runtime = state.mcp.lock().unwrap();
    let running = runtime.server.is_some();
    let (endpoint, calls, last_call, last_tool, last_error) = match &runtime.server {
        Some(s) => {
            let snap = mcp_server::stats_snapshot(s);
            (
                Value::String(format!("http://127.0.0.1:{}/mcp", s.port)),
                snap.get("calls").cloned().unwrap_or(json!(0)),
                snap.get("lastCallAt").cloned().unwrap_or(Value::Null),
                snap.get("lastTool").cloned().unwrap_or(Value::Null),
                snap.get("lastError").cloned().unwrap_or(Value::Null),
            )
        }
        None => (Value::Null, json!(0), Value::Null, Value::Null, Value::Null),
    };
    if !running {
        // 没跑起来时清掉旧的句柄，避免状态错位
        runtime.server = None;
    }
    json!({
        "enabled": enabled,
        "running": running,
        "port": if running { json!(port) } else { json!(0) },
        "configuredPort": configured,
        "portSource": if configured.is_some() { "setting" } else if std::env::var("SOMETHING_MCP_PORT").is_ok() { "env" } else { "default" },
        "endpoint": endpoint,
        "tokenSet": token_set,
        "calls": calls,
        "lastCallAt": last_call,
        "lastTool": last_tool,
        "lastError": last_error
    })
}

/// 设置里是否启用过 MCP（启动时判断用）。
pub fn is_enabled(conn: &Connection) -> bool {
    config(conn).0
}

/// 启动时拉起服务（调用方已持有连接锁）。
pub fn start_on_boot(state: &AppState, conn: &Connection) -> Result<u16, ApiError> {
    start_server(state, conn)
}

fn start_server(state: &AppState, conn: &Connection) -> Result<u16, ApiError> {
    let (_enabled, configured) = config(conn);
    let port = configured.unwrap_or_else(default_port);
    let token = ensure_token(conn)?;
    let version = env!("CARGO_PKG_VERSION").to_string();
    let server = mcp_server::start(port, token, state.conn.clone(), version)
        .map_err(|e| ApiError::new("MCP_START_FAILED", &e))?;
    let mut runtime = state.mcp.lock().unwrap();
    if let Some(old) = runtime.server.take() {
        old.stop();
    }
    runtime.server = Some(server);
    Ok(port)
}

pub fn handle(state: &AppState, method: &str, p: &Value) -> Result<Value, ApiError> {
    let conn = state
        .conn
        .lock()
        .map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
    match method {
        "status" => Ok(status_value(state, &conn)),
        "setEnabled" => {
            let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            let port = p.get("port").and_then(|v| v.as_i64()).filter(|v| (1024..=65535).contains(v));
            let mut cfg = read_setting(&conn, "mcp").unwrap_or_else(|| json!({}));
            if !cfg.is_object() {
                cfg = json!({});
            }
            cfg["enabled"] = json!(enabled);
            if let Some(port) = port {
                cfg["port"] = json!(port);
            }
            db::with_tx(&conn, |c| write_setting(c, "mcp", &cfg))?;
            // 先停旧实例，再按新配置启动
            if let Some(old) = state.mcp.lock().unwrap().server.take() {
                old.stop();
            }
            let mut last_error: Option<String> = None;
            if enabled {
                if let Err(e) = start_server(state, &conn) {
                    last_error = Some(format!("{}: {}", e.code, e.message));
                }
            }
            let mut out = status_value(state, &conn);
            if let Some(err) = last_error {
                out["lastError"] = json!(err);
            }
            Ok(out)
        }
        "revealToken" => {
            let token = ensure_token(&conn)?;
            Ok(json!({ "token": token }))
        }
        "rotateToken" => {
            let token = random_token();
            write_setting(&conn, TOKEN_KEY, &json!(token.clone()))?;
            // 换令牌要重启服务，旧客户端的 Bearer 立即失效
            if let Some(old) = state.mcp.lock().unwrap().server.take() {
                old.stop();
            }
            let (enabled, _) = config(&conn);
            if enabled {
                let _ = start_server(state, &conn);
            }
            Ok(json!({ "token": token }))
        }
        other => Err(ApiError::not_migrated(&format!("mcp:{}", other))),
    }
}
