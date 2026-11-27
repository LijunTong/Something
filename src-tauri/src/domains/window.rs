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
            w.hide().map_err(e)?;
            Ok(json!(true))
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
