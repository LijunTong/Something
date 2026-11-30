// 窗口控制：与 Electron 版 window:* 行为对齐（关闭走托盘隐藏，最小化/最大化直连）。
use crate::db::ApiError;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

fn win(app: &AppHandle) -> Result<tauri::WebviewWindow, ApiError> {
    app.get_webview_window("main").ok_or_else(|| ApiError::new("WINDOW_NOT_FOUND", "主窗口不存在"))
}

fn e(err: tauri::Error) -> ApiError {
    ApiError::new("WINDOW_ERROR", err.to_string())
}

/// 读 window 设置段里的开关；读不到时用历史默认值。
fn window_flag(app: &AppHandle, key: &str, default: bool) -> bool {
    let state = app.state::<crate::AppState>();
    let guard = match state.conn.lock() {
        Ok(g) => g,
        Err(_) => return default,
    };
    crate::net::setting_json(&guard, "window")
        .get(key)
        .and_then(|v| v.as_bool())
        .unwrap_or(default)
}

/// 关窗行为跟随设置：勾了「关闭窗口时最小化到托盘」就隐藏，否则真正退出应用。
pub fn close_to_tray(app: &AppHandle) -> bool {
    window_flag(app, "closeToTray", true)
}

/// 最小化是否也收进托盘（与关窗分开配置）。
pub fn minimize_to_tray(app: &AppHandle) -> bool {
    window_flag(app, "minimizeToTray", false)
}

pub fn handle(app: &AppHandle, method: &str, _p: &Value) -> Result<Value, ApiError> {
    let w = win(app)?;
    match method {
        "minimize" => {
            w.minimize().map_err(e)?;
            Ok(json!(true))
        }
        "toggleMaximize" => {
            if w.is_maximized().map_err(e)? {
                w.unmaximize().map_err(e)?;
                Ok(json!(false))
            } else {
                w.maximize().map_err(e)?;
                Ok(json!(true))
            }
        }
        "close" => {
            if close_to_tray(app) {
                w.hide().map_err(e)?;
                Ok(json!({ "hidden": true }))
            } else {
                // 走和点窗口 × 完全一致的分支：让 on_window_event 里的退出逻辑作数
                let _ = w.close();
                Ok(json!({ "hidden": false }))
            }
        }
        "isMaximized" => Ok(json!(w.is_maximized().map_err(e)?)),
        "isMinimized" => Ok(json!(w.is_minimized().map_err(e)?)),
        "setFullScreen" => {
            let on = crate::db::boolv(_p, "on").or_else(|| crate::db::boolv(_p, "value")).unwrap_or(false);
            w.set_fullscreen(on).map_err(e)?;
            Ok(json!(on))
        }
        "isFullScreen" => Ok(json!(w.is_fullscreen().map_err(e)?)),
        other => Err(ApiError::not_migrated(&format!("window:{}", other))),
    }
}
