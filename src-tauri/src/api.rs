// 单一 IPC 入口：渲染层只认 window.api.<domain>.<method>()，这里做白名单分派。
// 与 Electron 版的 ipc/registry 等价：未知 domain/method 一律返回 NOT_MIGRATED，不静默放行。
use crate::db::ApiError;
use serde_json::{json, Value};

/// 允许「只传一个 id」简写参数的域；其余域必须显式传对象。
const SCALAR_ID_DOMAINS: &[&str] = &[
    "todo", "project", "schedule", "notification", "weather", "report", "pomodoro", "feed", "mail",
];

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
    // 前端桥有的方法按位置传 id（bridge().todo.removeList(id)），到了这里就是一个裸字符串；
    // 统一折成 { id } 再进各 domain，免得每个 handler 都要兼容标量。
    // settings/system/log 这类按 key 取值的域不在此列。
    let p = match params {
        Some(Value::String(s)) if SCALAR_ID_DOMAINS.contains(&domain.as_str()) => json!({ "id": s }),
        Some(Value::Number(n)) if SCALAR_ID_DOMAINS.contains(&domain.as_str()) => json!({ "id": n }),
        Some(v) => v,
        None => Value::Null,
    };
    // 写序号快照：只有真的写了库才广播 data-changed，读操作不会引起前端重复拉取。
    let write_before = crate::db::write_seq();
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
                "pomodoro" => crate::domains::pomodoro::handle_with(&app, &conn, &method, &p),
                "notification" => {
                    crate::domains::notification::handle_with(&app, &conn, &method, &p)
                }
                "search" => crate::domains::search::handle(&conn, &method, &p),
                "project" => crate::domains::project::handle(&conn, &method, &p),
                "report" => crate::domains::report::handle(&conn, &state.data_dir, &method, &p),
                "weather" => crate::domains::weather::handle(&conn, &method, &p),
                "feed" => crate::domains::feed::handle_logged(&conn, Some(&state.data_dir), &method, &p),
                "mail" => crate::domains::mail::handle(&conn, &method, &p),
                unknown => Err(ApiError::not_migrated(&format!("{}:{}", unknown, method))),
            }
        }
    };
    // 数据真的变了才通知渲染层刷新（侧栏角标、首页卡片、其他页面的 onDataChanged 都靠它）。
    // widget 域自己会广播一次，这里跳过避免重复。
    if r.is_ok() && domain != "widget" && crate::db::write_seq() > write_before {
        use tauri::Emitter;
        let _ = app.emit(
            "data-changed",
            json!({ "domain": domain, "action": method, "at": crate::db::now_ms() }),
        );
    }
    envelope(r)
}
