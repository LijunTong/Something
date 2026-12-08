//! 事件推送引擎：决定一条提醒走哪几条通道（应用内浮层 / 系统通知），并负责去重、免打扰、
//! 隐私与模块开关。对应 旧版 旧版服务/notify.cjs 的口径，但判断逻辑全在 Rust。
//!
//! 三条入口共用本模块：
//!   1. 前端主动上报 —— `notification.push` / 番茄钟状态跃迁；
//!   2. 后台扫描 —— 通知中心的派生条目（日程临近、待办逾期、重要邮件）到点后推一次；
//!   3. 设置页自检 —— `notification.test`。
//!
//! 无论走哪条通道，都先落一行 notification（通知中心可见、可计数、可标记已读），
//! 再决定要不要出浮层 / 出系统 toast。

use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use tauri::{Emitter, Manager};

const SEEN_KEY: &str = "notifySeen";
/// 同一条提醒在这段时间内只推一次（毫秒）。派生条目的 id 是稳定的，靠它做去重。
const DEDUPE_MS: i64 = 12 * 3_600_000;
/// 已推记录的保留时长：必须长于调用方可选的最长去重窗口（天气预警按 3 天算），
/// 否则记录被提前剪掉，一条持续生效的预警会反复重推。
const SEEN_KEEP_MS: i64 = 7 * 24 * 3_600_000;
/// 单次后台扫描最多推几条，避免开机瞬间一屏 toast。
const SCAN_LIMIT: usize = 3;

fn label(module: &str) -> &'static str {
    match module {
        "weather" => "天气",
        "schedule" => "日程",
        "todo" | "project" => "待办",
        "pomodoro" => "番茄钟",
        "mail" => "邮件",
        _ => "系统",
    }
}

/// 模块级开关的键：project 复用 todo，system 永远放行（自检要看得到效果）。
fn module_key(module: &str) -> Option<&'static str> {
    match module {
        "weather" => Some("weather"),
        "schedule" => Some("schedule"),
        "todo" | "project" => Some("todo"),
        "pomodoro" => Some("pomodoro"),
        "mail" => Some("mail"),
        _ => None,
    }
}

fn notify_cfg(conn: &Connection) -> Value {
    crate::domains::settings::read_all(conn)
        .ok()
        .and_then(|all| all.get("notify").cloned())
        .unwrap_or_else(|| json!({}))
}

fn on(v: &Value, k: &str, default: bool) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(default)
}

/// 本地时间「此刻是几点几分」，返回 (小时, 分钟)。
fn local_hm(conn: &Connection) -> (i64, i64) {
    let n = db::scalar_i64(conn, "SELECT CAST(strftime('%H%M', 'now', 'localtime') AS INTEGER)", &[])
        .unwrap_or(0);
    (n / 100, n % 100)
}

fn hm(text: &Value) -> Option<(i64, i64)> {
    let s = text.as_str()?;
    let (h, m) = s.split_once(':')?;
    Some((h.trim().parse().ok()?, m.trim().parse().ok()?))
}

/// 免打扰时段：22:00–08:00 这种跨天区间要按两段判断。
fn in_dnd(cfg: &Value, h: i64, m: i64) -> bool {
    if !on(cfg, "dndOn", false) {
        return false;
    }
    let (Some((sh, sm)), Some((eh, em))) = (
        hm(cfg.get("dndStart").unwrap_or(&Value::Null)),
        hm(cfg.get("dndEnd").unwrap_or(&Value::Null)),
    ) else {
        return false;
    };
    let now = h * 60 + m;
    let start = sh * 60 + sm;
    let end = eh * 60 + em;
    if start == end {
        return false;
    }
    if start < end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

fn seen_map(conn: &Connection) -> Map<String, Value> {
    db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[db::arg(Some(SEEN_KEY.into()))])
        .ok()
        .flatten()
        .and_then(|r| r.get("value").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn remember(conn: &Connection, id: &str, t: i64) -> Result<(), ApiError> {
    let mut map = seen_map(conn);
    map.retain(|_, v| {
        v.as_i64()
            .map(|ts| t - ts < SEEN_KEEP_MS)
            .unwrap_or(false)
    });
    map.insert(id.to_string(), json!(t));
    let body = Value::Object(map).to_string();
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key, value) VALUES (?, ?)",
        &[db::arg(Some(SEEN_KEY.into())), db::arg(Some(body))],
    )
    .map_err(ApiError::from)?;
    Ok(())
}

pub fn already_seen(conn: &Connection, id: &str) -> bool {
    already_seen_within(conn, id, DEDUPE_MS)
}

/// 自定义去重窗口：天气预警这类「持续生效」的提醒要按天级窗口判重，
/// 不能用派生提醒那份 12 小时口径。
pub fn already_seen_within(conn: &Connection, id: &str, window_ms: i64) -> bool {
    let t = db::now_ms();
    let mut map = seen_map(conn);
    match map.get(id).and_then(Value::as_i64) {
        Some(ts) if t - ts < window_ms => true,
        _ => {
            map.remove(id);
            false
        }
    }
}

/// 模块是否允许出现在通知里。通知中心与推送引擎共用这一处口径：
/// 用户关掉「通知 › 待办」之后，不只是不弹窗，通知中心里也不该再留着这一条。
pub fn module_allowed(conn: &Connection, module: &str) -> bool {
    module_allowed_with(&notify_cfg(conn), module)
}

/// 同上，但配置由调用方给：通知中心一次要判几十条，别每条都重读一遍设置。
pub fn module_allowed_with(cfg: &Value, module: &str) -> bool {
    match module_key(module) {
        // system / 未知模块没有开关位，永远放行
        None => true,
        Some(key) => on(cfg, key, true),
    }
}

/// 供通知中心读一次设置、批量判模块用。
pub fn notify_config(conn: &Connection) -> Value {
    notify_cfg(conn)
}

/// 推一条提醒。
///
/// `app` 为 None 时只落库 + 不推送（单元测试与后台无窗口场景）；
/// `force` 为 true 时跳过去重（设置页自检）。
pub fn push(
    app: Option<&tauri::AppHandle>,
    conn: &Connection,
    dto: &Value,
) -> Result<Value, ApiError> {
    let module = dto
        .get("module")
        .and_then(Value::as_str)
        .unwrap_or("system")
        .to_string();
    let title = dto.get("title").and_then(Value::as_str).unwrap_or("").to_string();
    let body = dto.get("body").and_then(Value::as_str).map(str::to_string);
    let level = match dto.get("level").and_then(Value::as_str) {
        Some("strong") => "strong",
        _ => "normal",
    };
    let force = dto.get("force").and_then(Value::as_bool).unwrap_or(false);
    // 可选自定义去重窗口（小时）。缺省走 DEDUPE_MS 那份 12 小时口径；
    // 天气预警要先按接口给的「持续生效」时段去重，由调用方传进来。
    let dedupe_ms = dto
        .get("dedupeHours")
        .and_then(Value::as_i64)
        .map(|h| h.clamp(1, 24 * 7) * 3_600_000)
        .unwrap_or(DEDUPE_MS);
    let explicit_id = dto.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let id = if explicit_id.is_empty() { db::uid("ntf") } else { explicit_id.clone() };
    if title.is_empty() {
        return Err(ApiError::invalid("title 必填"));
    }
    let cfg = notify_cfg(conn);
    if !force {
        if let Some(key) = module_key(&module) {
            if !on(&cfg, key, true) {
                return Ok(json!({ "ok": true, "id": null, "inApp": false, "system": false, "reason": "MODULE_OFF" }));
            }
        }
        if already_seen_within(conn, &id, dedupe_ms) {
            return Ok(json!({ "ok": true, "id": null, "inApp": false, "system": false, "reason": "DEDUPED" }));
        }
    }
    let in_app = on(&cfg, "inApp", true);
    let t = db::now_ms();
    if in_app {
        crate::domains::notification::push_system_id(
            conn,
            &explicit_id,
            &module,
            &title,
            &body.clone().unwrap_or_default(),
            level,
        )?;
    }
    if !force {
        remember(conn, &id, t)?;
    }
    let (h, m) = local_hm(conn);
    let dnd = in_dnd(&cfg, h, m);
    let mut system = false;
    if let Some(app) = app {
        if in_app {
            let sound = cfg
                .get("sounds")
                .and_then(|s| s.get(module_key(&module).unwrap_or("system")).cloned())
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "蜂鸣".into());
            let _ = app.emit(
                "notification-event",
                json!({
                    "id": id,
                    "module": module,
                    "level": level,
                    "title": title,
                    "body": body,
                    "at": t,
                    "sound": sound,
                }),
            );
        }
        // 系统 toast：窗口在前台时按设置静默（systemOnlyAway），免打扰时段一律不出。
        let focused = app
            .get_webview_window("main")
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false);
        let only_away = on(&cfg, "systemOnlyAway", true);
        if on(&cfg, "desktop", true) && !dnd && !(only_away && focused) {
            let privacy = cfg.get("privacy").and_then(Value::as_str).unwrap_or("full");
            let (toast_title, toast_body) = if privacy == "summary" {
                (format!("{}有新提醒", label(&module)), String::new())
            } else {
                (title.clone(), body.clone().unwrap_or_default())
            };
            system = toast(app, &toast_title, &toast_body).is_ok();
        }
    }
    Ok(json!({
        "ok": true,
        "id": id,
        "inApp": in_app,
        "system": system,
    }))
}

fn toast(app: &tauri::AppHandle, title: &str, body: &str) -> Result<(), ApiError> {
    use tauri_plugin_notification::NotificationExt;
    let mut b = app.notification().builder().title(title);
    if !body.is_empty() {
        b = b.body(body);
    }
    b.show().map_err(|e| ApiError::new("NOTIFY_FAILED", &e.to_string()))
}

/// 后台扫描：把通知中心里的派生条目（日程临近 / 待办逾期 / 项目任务 / 重要邮件）
/// 中还没推过的挑出来推一次。派生条目是「现算」的，所以这里也就是提醒的调度器。
pub fn scan(app: &tauri::AppHandle, conn: &Connection) -> usize {
    let Ok(items) = crate::domains::notification::derived(conn) else {
        return 0;
    };
    let mut sent = 0;
    for item in items {
        if sent >= SCAN_LIMIT {
            break;
        }
        if item.get("read").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if id.is_empty() || already_seen(conn, &id) {
            continue;
        }
        let dto = json!({
            "id": id,
            "module": item.get("module").cloned().unwrap_or(json!("system")),
            "level": item.get("level").cloned().unwrap_or(json!("normal")),
            "title": item.get("title").cloned().unwrap_or(json!("")),
            "body": item.get("body").cloned().unwrap_or(Value::Null),
        });
        if push(Some(app), conn, &dto).is_ok() {
            sent += 1;
        }
    }
    sent
}

/// 启动基线：把「这次启动之前就已经存在」的未读提醒登记为已见过，但不推送。
///
/// 这样升级后第一次开机不会被十几条历史提醒一起糊脸，而启动之后新产生的提醒
/// （刚建的待办、刚改的日程）仍然会正常推——因为快照是在 setup 里取的。
pub fn baseline(conn: &Connection) {
    let Ok(items) = crate::domains::notification::derived(conn) else {
        return;
    };
    let t = db::now_ms();
    for item in items {
        if item.get("read").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            if !id.is_empty() {
                let _ = remember(conn, id, t);
            }
        }
    }
}
