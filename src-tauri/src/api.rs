// 单一 IPC 入口：渲染层只认 window.api.<domain>.<method>()，这里做白名单分派。
// 与 Electron 版的 ipc/registry 等价：未知 domain/method 一律返回 NOT_MIGRATED，不静默放行。
use crate::db::ApiError;
use serde_json::{json, Value};

pub fn envelope(r: Result<Value, ApiError>) -> Value {
    match r {
        Ok(v) => json!({ "ok": true, "data": v }),
        Err(e) => json!({ "ok": false, "error": { "code": e.code, "message": e.message } }),
    }
}

#[tauri::command]
pub fn api_call(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    domain: String,
    method: String,
    params: Option<Value>,
) -> Value {
    let p = params.unwrap_or(Value::Null);
    let r = match domain.as_str() {
        "window" => crate::domains::window::handle(&app, &method, &p),
        "system" => crate::domains::system::handle(&app, &state, &method, &p),
        "log" => crate::domains::log::handle(&state, &method, &p),
        // mcp 会自己锁连接（还要锁运行期句柄），必须在连接锁之前分派，否则同线程二次加锁会死锁
        "mcp" => crate::domains::mcp::handle(&state, &method, &p),
        // widget 自己要锁连接（还要建窗口），同样不能先进连接锁
        "widget" => crate::domains::widget::handle(&app, &state, &method, &p),
        other => {
            let conn = match state.conn.lock() {
                Ok(c) => c,
                Err(_) => return envelope(Err(ApiError::new("DB_BUSY", "数据库连接被占用"))),
            };
            match other {
                "todo" => crate::domains::todo::handle(&conn, &method, &p),
                // 设置域拆三块：数据管理要文件路径、天气凭据要 qweather，其余留在 settings.rs
                "settings" if crate::domains::settings_data::is_data_method(&method) => {
                    crate::domains::settings_data::handle(
                        &conn,
                        &state.data_dir,
                        &state.db_file,
                        &method,
                        &p,
                    )
                }
                "settings" if crate::domains::weather_keys::is_weather_method(&method) => {
                    crate::domains::weather_keys::handle(&conn, &method, &p)
                }
                "settings" => crate::domains::settings::handle(&conn, &method, &p),
                "schedule" => crate::domains::schedule::handle(&conn, &method, &p),
                "pomodoro" => crate::domains::pomodoro::handle(&conn, &method, &p),
                "notification" => crate::domains::notification::handle(&conn, &method, &p),
                "search" => crate::domains::search::handle(&conn, &method, &p),
                "project" => crate::domains::project::handle(&conn, &method, &p),
                "report" => crate::domains::report::handle(&conn, &state.data_dir, &method, &p),
                "weather" => crate::domains::weather::handle(&conn, &method, &p),
                "feed" => crate::domains::feed::handle(&conn, &method, &p),
                "mail" => crate::domains::mail::handle(&conn, &method, &p),
                unknown => Err(ApiError::not_migrated(&format!("{}:{}", unknown, method))),
            }
        }
    };
    envelope(r)
}
