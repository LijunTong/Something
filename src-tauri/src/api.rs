// 单一 IPC 入口：渲染层只认 window.api.<domain>.<method>()，这里做白名单分派。
// 与 旧版的 ipc/registry 等价：未知 domain/method 一律返回 NOT_MIGRATED，不静默放行。
use crate::db::ApiError;
use tauri::Manager;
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
pub async fn api_call(
    app: tauri::AppHandle,
    domain: String,
    method: String,
    params: Option<Value>,
) -> Result<Value, String> {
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
    // 同步命令跑在主线程上：抓取订阅源、同步邮件这类要等网络的操作会把窗口拖成「未响应」。
    // 整份状态里的字段都是 Arc/PathBuf，克隆一份丢进阻塞线程池，主线程立刻回到事件循环。
    // 直接从 AppHandle 取状态再克隆：State<'_, _> 借的是本次 IPC 消息，跨 await 会活不过消息对象。
    let state = app.state::<crate::AppState>().inner().clone();
    let log_dir = state.data_dir.clone();
    let bg_app = app.clone();
    let bg_domain = domain.clone();
    let bg_method = method.clone();
    let r = match tauri::async_runtime::spawn_blocking(move || {
        dispatch(&bg_app, &state, &bg_domain, &bg_method, &p)
    })
    .await
    {
        Ok(r) => r,
        Err(e) => Err(ApiError::new("IPC_TASK_FAILED", format!("后台任务异常结束：{e}"))),
    };
    // 任何失败都要落日志：界面只弹一句 toast，用户看不到 domain/method/code，事后无法定位。
    // 只记 domain:method 与错误码/文案，不记 params（里面可能有凭据、正文这类不该入日志的内容）。
    if let Err(e) = &r {
        crate::domains::log::note(
            &log_dir,
            "error",
            "ipc",
            &format!("{}:{} {} {}", domain, method, e.code, e.message),
        );
    }
    // 数据真的变了才通知渲染层刷新（侧栏角标、首页卡片、其他页面的 onDataChanged 都靠它）。
    // widget 域自己会广播一次，这里跳过避免重复。
    if r.is_ok() && domain != "widget" && crate::db::write_seq() > write_before {
        use tauri::Emitter;
        let _ = app.emit(
            "data-changed",
            json!({ "domain": domain, "action": method, "at": crate::db::now_ms() }),
        );
    }
    Ok(envelope(r))
}

/// 真正的分派：只在阻塞线程池里跑，不碰事件循环。
fn dispatch(
    app: &tauri::AppHandle,
    state: &crate::AppState,
    domain: &str,
    method: &str,
    p: &Value,
) -> Result<Value, ApiError> {
    match domain {
        "window" => crate::domains::window::handle(app, method, p),
        "system" => crate::domains::system::handle(app, state, method, p),
        "log" => crate::domains::log::handle(state, method, p),
        // mcp 会自己锁连接（还要锁运行期句柄），必须在连接锁之前分派，否则同线程二次加锁会死锁
        "mcp" => crate::domains::mcp::handle(state, method, p),
        // widget 自己要锁连接（还要建窗口），同样不能先进连接锁
        "widget" => crate::domains::widget::handle(app, state, method, p),
        // 抓取订阅源要先放掉库锁再走网络：一个不可达的源原本能把所有其他 IPC 堵 20s 以上
        "feed" if method == "refresh" => crate::domains::feed::refresh_detached(state, p),
        // 邮件同理：sync / send / testAccount 里是 IMAP、SMTP 握手，慢起来会把所有 IPC 堵在锁上
        "mail" if crate::mail_net::is_network_method(method) => {
            crate::mail_net::handle_detached(state, method, p)
        }
        // 天气取数要联网 3~5 秒（和风），持锁联网时点菜单、切页都会卡住
        "weather" if method == "fetch" => {
            crate::domains::weather::fetch_detached(app, state, p)
        }
        // 每日一言是顶栏的装饰性取数，不碰数据库，别让它排在库锁后面
        "saying" => crate::domains::saying::handle(method),
        other => {
            let conn = match state.conn.lock() {
                Ok(c) => c,
                Err(_) => return Err(ApiError::new("DB_BUSY", "数据库连接被占用")),
            };
            match other {
                "todo" => crate::domains::todo::handle(&conn, method, p),
                // 设置域拆三块：数据管理要文件路径、天气凭据要 qweather，其余留在 settings.rs
                "settings" if crate::domains::settings_data::is_data_method(method) => {
                    crate::domains::settings_data::handle(
                        &conn,
                        &state.data_dir,
                        &state.db_file,
                        method,
                        p,
                    )
                }
                "settings" if crate::domains::weather_keys::is_weather_method(method) => {
                    crate::domains::weather_keys::handle(&conn, method, p)
                }
                "settings" => crate::domains::settings::handle(&conn, method, p),
                "schedule" => crate::domains::schedule::handle(&conn, method, p),
                "pomodoro" => crate::domains::pomodoro::handle_with(app, &conn, method, p),
                "notification" => crate::domains::notification::handle_with(app, &conn, method, p),
                "search" => crate::domains::search::handle(&conn, method, p),
                "project" => crate::domains::project::handle(&conn, method, p),
                "report" => crate::domains::report::handle(&conn, &state.data_dir, method, p),
                "weather" => crate::domains::weather::handle(&conn, method, p),
                "feed" => crate::domains::feed::handle_logged(&conn, Some(&state.data_dir), method, p),
                "mail" => crate::domains::mail::handle(&conn, method, p),
                unknown => Err(ApiError::not_migrated(&format!("{}:{}", unknown, method))),
            }
        }
    }
}
