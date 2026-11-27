// notification 域：Tauri 2 迁移中，暂未实现（渲染层 call() 会退到 fallback）。
use crate::db::ApiError;
use rusqlite::Connection;
use serde_json::Value;

pub fn handle(_conn: &Connection, method: &str, _p: &Value) -> Result<Value, ApiError> {
    Err(ApiError::not_migrated(&format!("notification:{}", method)))
}
