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
        "checkUpdate" => {
            let current = app.package_info().version.to_string();
            crate::update::check(&current)
        }
        "updateStatus" => Ok(crate::update::status()),
        "downloadUpdate" => {
            let version = db::s(p, "version").unwrap_or_else(|| app.package_info().version.to_string());
            let url = db::s(p, "url").ok_or_else(|| ApiError::invalid("url 必填"))?;
            crate::update::download(app.clone(), &version, &url)
        }
        "installUpdate" => crate::update::install(),
        "snoozeUpdate" => {
            let version = db::s(p, "version").unwrap_or_default();
            let until = p.get("until").and_then(|v| v.as_i64()).unwrap_or(0);
            let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
            crate::update::snooze(&conn, &version, until)
        }
        // 开机启动的唯一事实源是注册表 Run 项，设置页只做展示与写入口
        "setLaunchAtLogin" => {
            let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            crate::autostart::set_enabled(enabled)
                .map_err(|e| ApiError::new("AUTOSTART_FAILED", e))?;
            Ok(json!(enabled))
        }
        "loginItemEnabled" => Ok(json!(crate::autostart::is_enabled())),
        "trayInfo" => Ok(crate::tray::info(app)),
        // 托盘图标在任务栏上丢失时重建（菜单与角标一起刷新）
        "trayRecreate" => crate::tray::recreate(app)
            .map_err(|e| ApiError::new("TRAY_FAILED", format!("重建托盘失败：{}", e))),
        "trayHint" => Ok(json!(true)),
        other => {
            let _ = app;
            Err(ApiError::not_migrated(&format!("system:{}", other)))
        }
    }
}
