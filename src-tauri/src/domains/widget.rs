// 桌面挂件：多窗口 + 几何落库 + 拖出主窗口的监视。
// 与 Electron 版 electron/widget.cjs 行为对齐：同一张卡片只存在一份、最多 6 张、
// 几何一律夹进显示器工作区、锁定时系统层也不给拖/拉。
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::db::ApiError;

pub const CARD_KEYS: [&str; 8] = ["weather", "schedule", "todo", "project", "pomodoro", "feed", "mail", "notice"];
pub const MAX_WIDGETS: usize = 6;
const DEFAULT_W: f64 = 360.0;
const DEFAULT_H: f64 = 340.0;
const MIN_W: f64 = 260.0;
const MIN_H: f64 = 220.0;
const MAX_W: f64 = 1600.0;
const MAX_H: f64 = 1400.0;
/// 至少留这么多像素在屏内，避免窗口被拖到抓不回来
const KEEP_VISIBLE: f64 = 120.0;
/// 光标越界判定容差
const DRAG_EDGE: f64 = 6.0;
const DRAG_POLL_MS: u64 = 40;
const OUTSIDE_HOLD_MS: u128 = 100;
const DRAG_WATCH_MS: u128 = 20_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub card: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(rename = "alwaysOnTop")]
    pub always_on_top: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn is_card(card: &str) -> bool {
    CARD_KEYS.contains(&card)
}

fn f_or(v: &Value, key: &str, fallback: f64) -> f64 {
    v.get(key).and_then(|x| x.as_f64()).unwrap_or(fallback)
}

fn clamp_num(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_nan() {
        return lo;
    }
    v.max(lo).min(hi)
}

fn read_items(conn: &rusqlite::Connection) -> Vec<Item> {
    let raw = crate::net::setting_json(conn, "widgets");
    let list = raw.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut out: Vec<Item> = Vec::new();
    for it in list {
        let card = it.get("card").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !is_card(&card) {
            continue;
        }
        let id = format!("w-{}", card);
        if out.iter().any(|o| o.id == id) {
            continue;
        }
        out.push(Item {
            id,
            card,
            x: f_or(&it, "x", 0.0).round(),
            y: f_or(&it, "y", 0.0).round(),
            w: clamp_num(f_or(&it, "w", DEFAULT_W), MIN_W, MAX_W).round(),
            h: clamp_num(f_or(&it, "h", DEFAULT_H), MIN_H, MAX_H).round(),
            always_on_top: it.get("alwaysOnTop").and_then(|v| v.as_bool()).unwrap_or(false),
            locked: it.get("locked").and_then(|v| v.as_bool()).unwrap_or(false),
        });
        if out.len() >= MAX_WIDGETS {
            break;
        }
    }
    out
}

fn write_items(conn: &rusqlite::Connection, items: &[Item]) -> Result<(), ApiError> {
    let payload = json!({ "items": items });
    let raw = serde_json::to_string(&payload).unwrap_or_else(|_| "{\"items\":[]}".to_string());
    crate::db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)",
        &[json!("widgets"), json!(raw)],
    )?;
    Ok(())
}

fn areas(app: &AppHandle) -> Vec<Area> {
    let mut out = Vec::new();
    if let Ok(list) = app.available_monitors() {
        for m in list {
            let sf = m.scale_factor();
            let p = m.position();
            let s = m.size();
            let h = (s.height as f64 / sf) - 48.0; // 减去任务栏
            out.push(Area {
                x: p.x as f64 / sf,
                y: p.y as f64 / sf,
                w: s.width as f64 / sf,
                h: h.max(240.0),
            });
        }
    }
    if out.is_empty() {
        out.push(Area { x: 0.0, y: 0.0, w: 1280.0, h: 752.0 });
    }
    out
}

/// 选离 (cx,cy) 最近（或包含它）的显示器工作区
fn area_for(app: &AppHandle, cx: f64, cy: f64) -> Area {
    let list = areas(app);
    let mut best = list[0];
    let mut best_dist = f64::INFINITY;
    for a in list {
        let inside = cx >= a.x && cx <= a.x + a.w && cy >= a.y && cy <= a.y + a.h;
        if inside {
            return a;
        }
        let dx = (a.x - cx).max(0.0).max(cx - (a.x + a.w));
        let dy = (a.y - cy).max(0.0).max(cy - (a.y + a.h));
        let d = dx * dx + dy * dy;
        if d < best_dist {
            best_dist = d;
            best = a;
        }
    }
    best
}

/// 把几何夹进工作区，并告回哪一边被夹了（渲染层据此提示「已到边缘」）
fn clamp_rect(app: &AppHandle, x: f64, y: f64, w: f64, h_: f64) -> (f64, f64, f64, f64, Value) {
    let mut cx = x;
    let mut cy = y;
    let mut cw = w;
    let mut ch = h_;
    let a = area_for(app, cx + cw / 2.0, cy + ch / 2.0);
    let max_w = MAX_W.min(a.w);
    let max_h = MAX_H.min(a.h);
    cw = clamp_num(cw, MIN_W, max_w).round();
    ch = clamp_num(ch, MIN_H, max_h).round();
    let min_x = a.x - cw + KEEP_VISIBLE;
    let max_x = a.x + a.w - KEEP_VISIBLE;
    let min_y = a.y;
    let max_y = a.y + a.h - 64.0;
    cx = clamp_num(cx, min_x.min(max_x), max_x).round();
    cy = clamp_num(cy, min_y.min(max_y), max_y).round();
    let clamped = json!({
        "x": (cx - x.round()).abs() > 0.5,
        "y": (cy - y.round()).abs() > 0.5,
        "w": (cw - w.round()).abs() > 0.5,
        "h": (ch - h_.round()).abs() > 0.5,
    });
    (cx, cy, cw, ch, clamped)
}

fn fit_item(app: &AppHandle, it: &Item) -> Item {
    let (x, y, w, h, _) = clamp_rect(app, it.x, it.y, it.w, it.h);
    Item { x, y, w, h, ..it.clone() }
}

fn default_position(app: &AppHandle, index: usize) -> (f64, f64) {
    let a = area_for(app, 0.0, 0.0);
    let i = index % 3;
    let j = index % 4;
    (a.x + a.w - DEFAULT_W - 48.0 - (i as f64) * 28.0, a.y + 72.0 + (j as f64) * 28.0)
}

fn window_label(item: &Item) -> String {
    format!("widget-{}", item.card)
}

fn find_item(app: &AppHandle, id: &str) -> Option<Item> {
    let state = app.state::<crate::AppState>();
    let conn = state.conn.lock().ok()?;
    read_items(&conn).into_iter().find(|i| i.id == id)
}

/// 挂件列表变了就广播一次：首页卡片的「桌面」标记靠它刷新。
/// 在挂件窗口里收回（或系统层 Alt+F4 关窗）时，主窗口没有任何本地状态更新，
/// 少了这条广播「桌面」标记会一直留着，直到手动刷新。
fn notify_changed(app: &AppHandle) {
    let _ = app.emit("data-changed", json!({ "domain": "widget" }));
}

fn persist_item(app: &AppHandle, id: &str, f: impl FnOnce(&mut Item) -> bool) -> Result<Option<Item>, ApiError> {
    let state = app.state::<crate::AppState>();
    let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
    let mut items = read_items(&conn);
    let Some(it) = items.iter_mut().find(|i| i.id == id) else {
        return Err(ApiError::new("NOT_FOUND", format!("挂件不存在：{}", id)));
    };
    f(it);
    let snapshot = it.clone();
    write_items(&conn, &items)?;
    Ok(Some(snapshot))
}

/// 建窗必须在事件循环里做：命令线程里同步 build() 会把 IPC 回复一起卡住（实测窗口停在 about:blank）。
fn spawn_create(app: &AppHandle, item: Item) {
    let app = app.clone();
    std::thread::spawn(move || {
        let a = app.clone();
        if let Err(e) = app.run_on_main_thread(move || {
            if let Err(err) = create_window(&a, &item) {
                eprintln!("[widget] create failed: {} {}", err.code, err.message);
            }
        }) {
            eprintln!("[widget] run_on_main_thread failed: {}", e);
        }
    });
}

/// 关窗同样得回事件循环：命令线程里直接 destroy() 不会真的拆掉窗口。
fn spawn_destroy(app: &AppHandle, label: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let a = app.clone();
        if let Err(e) = app.run_on_main_thread(move || match a.get_webview_window(&label) {
            Some(w) => match w.destroy() {
                Ok(_) => eprintln!("[widget] destroyed {}", label),
                Err(err) => eprintln!("[widget] destroy {} failed: {}", label, err),
            },
            None => eprintln!("[widget] destroy: window {} already gone", label),
        }) {
            eprintln!("[widget] run_on_main_thread(destroy) failed: {}", e);
        }
    });
}

fn create_window(app: &AppHandle, item: &Item) -> Result<(), ApiError> {
    let label = window_label(item);
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    // 页面用「初始化脚本设 hash」而不是把 hash 写进 App 路径：
    // 自定义协议会把片段当路径的一部分，Windows 上实测会落到 about:blank。
    let init = format!(
        "location.hash = '#/widget/{}?id={}&surface=widget'",
        item.card,
        urlencoding(&item.id)
    );
    let win = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
        .title("桌面挂件")
        .initialization_script(&init)
        .inner_size(item.w, item.h)
        .position(item.x, item.y)
        .decorations(false)
        .transparent(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(!item.locked)
        .minimizable(false)
        .maximizable(false)
        .always_on_top(item.always_on_top)
        .visible(false)
        .build()
        .map_err(|e| ApiError::new("WINDOW_FAILED", format!("创建挂件窗口失败：{}", e)))?;

    // 用户从系统层关掉（Alt+F4）也要把配置清掉，否则下次启动会复活
    let app_for_event = app.clone();
    let id = item.id.clone();
    let w2 = win.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = w2.destroy();
            let state = app_for_event.state::<crate::AppState>();
            if let Ok(conn) = state.conn.lock() {
                let left: Vec<Item> = read_items(&conn).into_iter().filter(|i| i.id != id).collect();
                let _ = write_items(&conn, &left);
            }
            notify_changed(&app_for_event);
        }
    });
    let _ = win.show();
    Ok(())
}

fn urlencoding(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn cursor_logical(app: &AppHandle) -> (f64, f64) {
    #[cfg(windows)]
    unsafe {
        let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) != 0 {
            let sf = app
                .primary_monitor()
                .ok()
                .flatten()
                .map(|m| m.scale_factor())
                .unwrap_or(1.0);
            return (pt.x as f64 / sf, pt.y as f64 / sf);
        }
    }
    (0.0, 0.0)
}

fn main_rect(app: &AppHandle) -> Option<(f64, f64, f64, f64)> {
    let w = app.get_webview_window("main")?;
    let sf = w.scale_factor().unwrap_or(1.0);
    let p = w.outer_position().ok()?;
    let s = w.outer_size().ok()?;
    Some((p.x as f64 / sf, p.y as f64 / sf, s.width as f64 / sf, s.height as f64 / sf))
}

fn stop_drag(state: &crate::AppState) {
    if let Ok(mut guard) = state.widget_drag.lock() {
        if let Some(flag) = guard.take() {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

fn start_drag(app: &AppHandle, card: &str, state: &crate::AppState) {
    stop_drag(state);
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.widget_drag.lock() {
        *guard = Some(flag.clone());
    }
    let app = app.clone();
    let card = card.to_string();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut outside_at: Option<std::time::Instant> = None;
        loop {
            if flag.load(Ordering::SeqCst) {
                return;
            }
            if started.elapsed().as_millis() > DRAG_WATCH_MS {
                return;
            }
            let Some((mx, my, mw, mh)) = main_rect(&app) else { return };
            let (cx, cy) = cursor_logical(&app);
            let outside = cx < mx - DRAG_EDGE
                || cx > mx + mw + DRAG_EDGE
                || cy < my - DRAG_EDGE
                || cy > my + mh + DRAG_EDGE;
            if !outside {
                outside_at = None;
            } else {
                let now = std::time::Instant::now();
                if outside_at.is_none() {
                    outside_at = Some(now);
                } else if now.duration_since(outside_at.unwrap()).as_millis() >= OUTSIDE_HOLD_MS {
                    let _ = app.emit("widget-drag-out", json!({ "card": card }));
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(DRAG_POLL_MS));
        }
    });
}

fn live_windows(app: &AppHandle) -> Vec<tauri::WebviewWindow> {
    app.webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with("widget-"))
        .map(|(_, w)| w)
        .collect()
}

fn create(app: &AppHandle, p: &Value) -> Result<Value, ApiError> {
    let card = p.get("card").and_then(|v| v.as_str()).unwrap_or("");
    if !is_card(card) {
        return Err(ApiError::invalid(format!("未知卡片：{}", card)));
    }
    let state = app.state::<crate::AppState>();
    let (existing, count) = {
        let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
        let items = read_items(&conn);
        (items.iter().find(|i| i.card == card).cloned(), items.len())
    };
    if let Some(it) = existing {
        if let Some(w) = app.get_webview_window(&window_label(&it)) {
            let _ = w.show();
            let _ = w.set_focus();
        }
        return Ok(json!({ "id": it.id, "created": false, "reason": "exists" }));
    }
    let live = count;
    if live >= MAX_WIDGETS {
        return Err(ApiError::invalid(format!(
            "最多同时钉 {} 张卡片到桌面，先收回一张再试",
            MAX_WIDGETS
        )));
    }
    let (sx, sy) = default_position(app, live);
    let draft = Item {
        id: format!("w-{}", card),
        card: card.to_string(),
        x: f_or(p, "x", sx),
        y: f_or(p, "y", sy),
        w: DEFAULT_W,
        h: DEFAULT_H,
        always_on_top: p.get("alwaysOnTop").and_then(|v| v.as_bool()).unwrap_or(false),
        locked: false,
    };
    let item = fit_item(app, &draft);
    {
        let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
        let mut items = read_items(&conn);
        items.push(item.clone());
        write_items(&conn, &items)?;
    }
    spawn_create(app, item.clone());
    notify_changed(app);
    Ok(json!({ "id": item.id, "created": true, "reason": "ok" }))
}

pub fn restore_all(app: &AppHandle) -> usize {
    let state = app.state::<crate::AppState>();
    let items = {
        let Ok(conn) = state.conn.lock() else { return 0 };
        let raw = read_items(&conn);
        let fixed: Vec<Item> = raw.iter().map(|i| fit_item(app, i)).collect();
        let _ = write_items(&conn, &fixed);
        fixed
    };
    for it in &items {
        let _ = create_window(app, it);
    }
    items.len()
}

pub fn handle(app: &AppHandle, state: &crate::AppState, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "list" => {
            let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
            let items = read_items(&conn);
            Ok(json!({ "items": items, "max": MAX_WIDGETS, "live": live_windows(app).len() }))
        }
        "create" => create(app, p),
        "dropAtCursor" => {
            let card = p.get("card").and_then(|v| v.as_str()).unwrap_or("");
            if !is_card(card) {
                return Err(ApiError::invalid(format!("未知卡片：{}", card)));
            }
            let (cx, cy) = cursor_logical(app);
            if let Some((mx, my, mw, mh)) = main_rect(app) {
                if cx >= mx && cx <= mx + mw && cy >= my && cy <= my + mh {
                    return Ok(json!({ "created": false, "reason": "inside" }));
                }
            }
            let mut payload = json!({ "card": card, "x": cx - 40.0, "y": cy - 24.0 });
            payload["alwaysOnTop"] = json!(false);
            let r = create(app, &payload)?;
            Ok(r)
        }
        "remove" => {
            let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(card) = CARD_KEYS.iter().find(|c| id == format!("w-{}", c)) {
                spawn_destroy(app, format!("widget-{}", card));
            }
            let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
            let left: Vec<Item> = read_items(&conn).into_iter().filter(|i| i.id != id).collect();
            write_items(&conn, &left)?;
            drop(conn);
            notify_changed(app);
            Ok(json!(true))
        }
        "removeAll" => {
            for w in live_windows(app) {
                spawn_destroy(app, w.label().to_string());
            }
            let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
            write_items(&conn, &[])?;
            drop(conn);
            notify_changed(app);
            Ok(json!(true))
        }
        "patch" => {
            let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let patch = p.get("patch").cloned().unwrap_or_else(|| json!({}));
            let item = persist_item(app, &id, |it| {
                if let Some(v) = patch.get("alwaysOnTop").and_then(|v| v.as_bool()) {
                    it.always_on_top = v;
                }
                if let Some(v) = patch.get("locked").and_then(|v| v.as_bool()) {
                    it.locked = v;
                }
                true
            })?;
            if let (Some(it), Some(w)) = (&item, app.get_webview_window(&format!("widget-{}", id.trim_start_matches("w-")))) {
                let _ = w.set_always_on_top(it.always_on_top);
                let _ = w.set_resizable(!it.locked);
            }
            Ok(item.map(|i| json!(i)).unwrap_or(Value::Null))
        }
        "move" | "setBounds" => {
            let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let cur = find_item(app, &id).ok_or_else(|| ApiError::new("NOT_FOUND", format!("挂件不存在：{}", id)))?;
            if cur.locked {
                if let Some(w) = app.get_webview_window(&format!("widget-{}", cur.card)) {
                    let sf = w.scale_factor().unwrap_or(1.0);
                    let pos = w.outer_position().unwrap_or_default();
                    let size = w.outer_size().unwrap_or_default();
                    return Ok(json!({
                        "x": pos.x as f64 / sf, "y": pos.y as f64 / sf,
                        "width": size.width as f64 / sf, "height": size.height as f64 / sf,
                        "clamped": { "x": false, "y": false, "w": false, "h": false }
                    }));
                }
                return Ok(Value::Null);
            }
            let w_new = if method == "setBounds" { f_or(p, "w", cur.w) } else { cur.w };
            let h_new = if method == "setBounds" { f_or(p, "h", cur.h) } else { cur.h };
            let (x, y, w, h, clamped) =
                clamp_rect(app, f_or(p, "x", cur.x), f_or(p, "y", cur.y), w_new, h_new);
            let _ = persist_item(app, &id, |it| {
                it.x = x;
                it.y = y;
                it.w = w;
                it.h = h;
                true
            })?;
            if let Some(win) = app.get_webview_window(&format!("widget-{}", cur.card)) {
                let _ = win.set_position(LogicalPosition::new(x, y));
                if method == "setBounds" {
                    let _ = win.set_size(LogicalSize::new(w, h));
                }
            }
            Ok(json!({ "x": x, "y": y, "width": w, "height": h, "clamped": clamped }))
        }
        "bounds" => {
            let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let Some(it) = find_item(app, id) else { return Ok(Value::Null) };
            let Some(w) = app.get_webview_window(&format!("widget-{}", it.card)) else {
                return Ok(Value::Null);
            };
            let sf = w.scale_factor().unwrap_or(1.0);
            let pos = w.outer_position().unwrap_or_default();
            let size = w.outer_size().unwrap_or_default();
            Ok(json!({
                "x": pos.x as f64 / sf, "y": pos.y as f64 / sf,
                "width": size.width as f64 / sf, "height": size.height as f64 / sf
            }))
        }
        "focus" => {
            let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let Some(it) = find_item(app, id) else { return Ok(json!(false)) };
            if let Some(w) = app.get_webview_window(&format!("widget-{}", it.card)) {
                let _ = w.show();
                let _ = w.set_focus();
                return Ok(json!(true));
            }
            Ok(json!(false))
        }
        "navigateMain" => {
            let to = p.get("to").and_then(|v| v.as_str()).unwrap_or("/").to_string();
            let _ = app.emit("app-navigate", to.clone());
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            Ok(json!(true))
        }
        "showAll" => {
            let list = live_windows(app);
            let n = list.len();
            for w in list {
                let _ = w.show();
            }
            Ok(json!(n))
        }
        "hideAll" => {
            let list = live_windows(app);
            let n = list.len();
            for w in list {
                let _ = w.hide();
            }
            Ok(json!(n))
        }
        "armDrag" => {
            let card = p.get("card").and_then(|v| v.as_str()).unwrap_or("");
            if !is_card(card) {
                return Ok(json!(false));
            }
            start_drag(app, card, state);
            Ok(json!(true))
        }
        "disarmDrag" => {
            stop_drag(state);
            Ok(json!(true))
        }
        other => Err(ApiError::not_migrated(&format!("widget:{}", other))),
    }
}
