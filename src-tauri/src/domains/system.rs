// 系统域：版本信息、外链/目录打开、更新检查占位。
use crate::db::{self, ApiError};
use serde_json::{json, Value};
use std::process::Command;
use tauri::Manager;

pub fn handle(app: &tauri::AppHandle, state: &crate::AppState, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "info" => Ok(json!({
            "appVersion": app.package_info().version.to_string(),
            "version": app.package_info().version.to_string(),
            "platform": "win32",
            "arch": "x64",
            "engine": "tauri",
            "electronVersion": null,
            "dataDir": state.data_dir.to_string_lossy(),
            "dbFile": state.db_file.to_string_lossy(),
            "schemaVersion": state.schema_version,
        })),
        "ping" => Ok(json!("pong")),
        "openExternal" => {
            let url = db::s(p, "url").ok_or_else(|| ApiError::invalid("url 必填"))?;
            Command::new("cmd")
                .args(["/C", "start", "", &url])
                .spawn()
                .map_err(|e| ApiError::new("SPAWN_FAILED", e.to_string()))?;
            Ok(json!(true))
        }
        "openPath" => {
            let path = db::s(p, "path").ok_or_else(|| ApiError::invalid("path 必填"))?;
            Command::new("explorer")
                .arg(path)
                .spawn()
                .map_err(|e| ApiError::new("SPAWN_FAILED", e.to_string()))?;
            Ok(json!(true))
        }
        "chooseDir" => Err(ApiError::not_migrated("system:chooseDir")),
        "checkUpdate" => Ok(json!({
            "current": app.package_info().version.to_string(),
            "latest": app.package_info().version.to_string(),
            "hasUpdate": false,
            "migrated": false,
            "url": "https://github.com/LijunTong/Something/releases",
            "repo": "LijunTong/Something",
            "name": "",
            "publishedAt": "",
            "notes": "",
            "asset": null,
            "noRelease": false,
            "checkedAt": db::now_ms(),
        })),
        "updateStatus" => Ok(json!({ "state": "idle", "percent": 0 })),
        "downloadUpdate" | "installUpdate" => Err(ApiError::not_migrated(&format!("system:{}", method))),
        "setLaunchAtLogin" => Err(ApiError::not_migrated("system:setLaunchAtLogin")),
        "loginItemEnabled" => Ok(json!(false)),
        "trayInfo" => Ok(json!({ "enabled": true, "tip": "几件事" })),
        "trayHint" => Ok(json!(true)),
        other => {
            let _ = app;
            Err(ApiError::not_migrated(&format!("system:{}", other)))
        }
    }
}
