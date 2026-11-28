// mcp 域：Tauri 版内置的 MCP 服务尚未移植（Electron 版在 main.cjs:404-454 启停 server.cjs）。
// 这里返回一个结构合法的「未启动」状态，让设置页能正常渲染而不是弹红条；写操作明确拒绝。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

fn status(conn: &Connection) -> Result<Value, ApiError> {
    // 只读配置里的开关与端口，不启动任何监听
    let raw = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[json!("mcp")])?;
    let cfg = raw
        .and_then(|r| r.get("value").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));
    let enabled = cfg.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let configured = cfg.get("port").and_then(|v| v.as_i64());
    Ok(json!({
        "enabled": false,
        "port": 0,
        "configuredPort": configured,
        "portSource": "default",
        "endpoint": Value::Null,
        "tokenSet": false,
        "calls": 0,
        "lastCallAt": Value::Null,
        "lastTool": Value::Null,
        "lastError": if enabled {
            Some("Tauri 版暂未内置 MCP 服务；如需 Agent 写入计划，请先用 Electron 版或直接调用项目计划页")
        } else {
            None
        }
    }))
}

pub fn handle(conn: &Connection, method: &str, _p: &Value) -> Result<Value, ApiError> {
    match method {
        "status" => status(conn),
        "setEnabled" | "revealToken" | "rotateToken" => Err(ApiError::new(
            "NOT_MIGRATED",
            "Tauri 版暂未内置 MCP 服务（启用 / 令牌相关操作不可用）",
        )),
        other => Err(ApiError::not_migrated(&format!("mcp:{}", other))),
    }
}
