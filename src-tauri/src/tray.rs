// 托盘：菜单（每个功能的快捷入口 + 数字角标）+ 图标角标 + 开机启动开关。
//
// 托盘菜单在 Tauri 里是「一次性构建的静态菜单」，所以任何计数变化后都要
// 重建一份塞回 tray.set_menu。重建成本是几十微秒，30 秒一次完全可以接受。

use rusqlite::Connection;
use serde_json::json;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

pub const TRAY_ID: &str = "something-tray";

/// 托盘图标：优先用从 `icons/icon.ico` 里导出的 32px 帧（与原图完全一致、在托盘尺寸下最清晰），
/// 取不到时退回窗口图标，保证托盘上永远能看到应用自己的图标。
fn tray_icon(app: &AppHandle) -> Option<tauri::image::Image<'static>> {
    match tauri::image::Image::from_bytes(include_bytes!("../icons/tray-32.png")) {
        Ok(img) => return Some(img),
        // 打出来：托盘图标为空时 Windows 那边是「静默失败」，只剩一个看不见的隐藏窗口，
        // 排查时没有任何线索，所以这里必须留一行。
        Err(e) => eprintln!("[tray] 读取 icons/tray-32.png 失败：{}", e),
    }
    // 兜底：窗口图标是借用 AppHandle 的，复制成 owned 才能和上面统一成 'static
    match app.default_window_icon() {
        Some(i) => Some(tauri::image::Image::new_owned(
            i.rgba().to_vec(),
            i.width(),
            i.height(),
        )),
        None => {
            eprintln!("[tray] 窗口图标也不可用，改用代码绘制的兜底图标");
            Some(fallback_icon())
        }
    }
}

/// 兜底图标：32×32 实心方块 + 四宫格白点，不依赖任何外部资源。
/// 为什么要有它：Windows 的 Shell_NotifyIcon 在 hIcon 为 NULL 时直接失败且不报错，
/// 托盘会「创建成功但什么都看不见」，用户只知道「托盘没了」。
fn fallback_icon() -> tauri::image::Image<'static> {
    const N: u32 = 32;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let i = ((y * N + x) * 4) as usize;
            // 圆角方块：中心 24×24 区域用品牌青绿，四角透明
            let dx = if x < 16 { 16 - x } else { x - 15 };
            let dy = if y < 16 { 16 - y } else { y - 15 };
            let inside = (dx + dy) <= 20;
            let dot = {
                let gx = matches!(x, 10..=13) || matches!(x, 18..=21);
                let gy = matches!(y, 10..=13) || matches!(y, 18..=21);
                gx && gy
            };
            if dot {
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            } else if inside {
                rgba[i..i + 4].copy_from_slice(&[15, 118, 110, 255]);
            }
        }
    }
    tauri::image::Image::new_owned(rgba, N, N)
}

/// 托盘要考虑的计数：全部来自本地库，没有网络请求。
#[derive(Default, Clone, Copy)]
pub struct Counts {
    /// 逾期 + 今天到期的未完成待办
    pub todo: i64,
    /// 今天的日程
    pub schedule: i64,
    /// 未读通知（真实行，不含派生）
    pub notice: i64,
    /// 未读文章
    pub feed: i64,
    /// 未读邮件
    pub mail: i64,
    /// 番茄钟：None=空闲，Some((阶段, 剩余秒))
    pub pomo: Option<(&'static str, i64)>,
}

impl Counts {
    /// 菜单签名：番茄钟只比「阶段」，不比剩余秒数。
    /// 菜单里一旦带倒计时，专注时每秒都会重建菜单，系统会把已经弹出的右键菜单直接关掉
    /// （用户想点「暂停」时菜单一直消失）。倒计时放 tooltip 里逐秒刷新不会关菜单。
    pub fn menu_signature(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}",
            self.todo,
            self.schedule,
            self.notice,
            self.feed,
            self.mail,
            self.pomo.map(|(name, _)| name).unwrap_or("")
        )
    }

    /// 提示气泡的签名：含剩余秒数，每秒都可能变。
    pub fn tip_signature(&self) -> String {
        match self.pomo {
            Some((name, remain)) => format!("{}|{}|{}|{}|{}|{}|{}", self.todo, self.schedule, self.notice, self.feed, self.mail, name, remain),
            None => format!("{}|{}|{}|{}|{}|", self.todo, self.schedule, self.notice, self.feed, self.mail),
        }
    }
}

fn scalar(conn: &Connection, sql: &str, args: &[serde_json::Value]) -> i64 {
    crate::db::scalar_i64(conn, sql, args).unwrap_or(0)
}

/// 通知未读数走 unified 视图（200 行真实通知 + 多条派生 SQL），而托盘每秒刷新一次。
/// 这里缓存 30 秒：侧栏角标仍走 IPC 实时计算。
/// 缓存额外记下写入序号：库里刚有写操作（标记已读、新通知进来）时立刻作废，
/// 否则用户点完「全部已读」，托盘还会显示旧的未读数，和首页卡片对不上。
static NOTICE_CACHE: std::sync::Mutex<Option<(u64, std::time::Instant, i64)>> =
    std::sync::Mutex::new(None);

fn notice_count(conn: &Connection) -> i64 {
    let seq = crate::db::write_seq();
    if let Ok(guard) = NOTICE_CACHE.lock() {
        if let Some((cached_seq, at, n)) = *guard {
            if cached_seq == seq && at.elapsed() < std::time::Duration::from_secs(30) {
                return n;
            }
        }
    }
    // 与侧栏「通知」角标同口径：notification.counts().unread 统计的是
    // unified 视图（真实通知 + 日程临近/待办逾期/重要邮件等派生条目），
    // 只数 notification 表会少掉派生项。
    let n = crate::domains::notification::counts(conn)
        .map(|v| v.get("unread").and_then(|n| n.as_i64()).unwrap_or(0))
        .unwrap_or(0);
    if let Ok(mut guard) = NOTICE_CACHE.lock() {
        *guard = Some((seq, std::time::Instant::now(), n));
    }
    n
}

/// 本地零点与次日零点（毫秒）：交给 SQLite 算，避免自己处理时区与夏令时。
fn day_bounds(conn: &Connection) -> (i64, i64) {
    let start = scalar(
        conn,
        "SELECT CAST(strftime('%s','now','localtime','start of day','utc') AS INTEGER) * 1000",
        &[],
    );
    let end = scalar(
        conn,
        "SELECT CAST(strftime('%s','now','localtime','start of day','+1 day','utc') AS INTEGER) * 1000",
        &[],
    );
    if end > start {
        (start, end)
    } else {
        (0, i64::MAX)
    }
}

pub fn counts(conn: &Connection) -> Counts {
    let (day_start, day_end) = day_bounds(conn);
    let mut c = Counts::default();
    // 与侧栏「待办」角标同口径：未开始 + 进行中（不限日期），否则两处数字对不上。
    c.todo = scalar(
        conn,
        "SELECT COUNT(*) FROM todo WHERE status IN ('未开始','进行中')",
        &[],
    );
    // 与侧栏「日程」角标同口径：复用 schedule::range 的重复展开、隐藏日历与已取消过滤，
    // 不能直接 COUNT schedule 表，否则重复日程/隐藏日历会让两处数字对不上。
    c.schedule = crate::domains::schedule::range(
        conn,
        &json!({ "from": day_start, "to": day_end }),
    )
    .map(|v| v.as_array().map(|a| a.len() as i64).unwrap_or(0))
    .unwrap_or(0);
    c.notice = notice_count(conn);
    c.feed = scalar(conn, "SELECT COUNT(*) FROM feed_item WHERE read = 0", &[]);
    // 与首页邮件卡、侧栏「邮件」角标同口径：只数启用账户的**收件箱**未读。
    // 已发送/草稿/垃圾箱里的 read = 0 不算——别的设备发出的邮件同步进来常是未读，
    // 按全表 read = 0 数会让托盘多出几封，和首页卡片对不上。
    c.mail = scalar(
        conn,
        "SELECT COUNT(*) FROM mail m JOIN mail_folder fo ON fo.id = m.folder_id \
         WHERE m.read = 0 AND fo.kind = 'inbox' \
         AND m.account_id IN (SELECT id FROM mail_account WHERE enabled = 1)",
        &[],
    );
    if let Ok(Some(row)) = crate::db::query_one(
        conn,
        "SELECT phase, remain_sec, ends_at FROM pomodoro_state WHERE id = 1",
        &[],
    ) {
        let phase = row
            .get("phase")
            .and_then(|v| v.as_str())
            .unwrap_or("idle")
            .to_string();
        // 番茄钟的相位只有 idle/running/paused/break（见 domains/pomodoro.rs）。
        // running 时用 ends_at 现算，避免依赖库里可能滞后的 remain_sec，托盘才能逐秒倒数。
        let mut remain = row.get("remainSec").and_then(|v| v.as_i64()).unwrap_or(0);
        if phase == "running" {
            if let Some(ends) = row.get("endsAt").and_then(|v| v.as_i64()) {
                remain = ((ends - crate::db::now_ms()) / 1000).max(0);
            }
        }
        c.pomo = match phase.as_str() {
            "running" => Some(("专注中", remain)),
            "paused" => Some(("已暂停", remain)),
            "break" => Some(("休息中", remain)),
            _ => None,
        };
    }
    c
}

fn clock(sec: i64) -> String {
    let s = sec.max(0);
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn tooltip(c: &Counts) -> String {
    let mut parts: Vec<String> = Vec::new();
    if c.todo > 0 {
        parts.push(format!("待办 {}", c.todo));
    }
    if c.notice > 0 {
        parts.push(format!("未读通知 {}", c.notice));
    }
    if let Some((name, remain)) = c.pomo {
        parts.push(format!("{} {}", name, clock(remain)));
    }
    if parts.is_empty() {
        "几件事 · 单击显示 / 隐藏窗口".to_string()
    } else {
        format!("几件事 · {}", parts.join(" · "))
    }
}

/// 菜单里的番茄钟文案：只写阶段，不写倒计时（见 Counts::menu_signature）。
fn pomo_menu_text(c: &Counts) -> String {
    match c.pomo {
        Some((name, _)) => format!("番茄钟  {}", name),
        None => "番茄钟".to_string(),
    }
}

fn nav_label(text: &str, count: i64) -> String {
    if count > 0 {
        format!("{}  ({})", text, count)
    } else {
        text.to_string()
    }
}

fn build_menu(app: &AppHandle, c: &Counts) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, "open", "显示主窗口", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let home = MenuItem::with_id(app, "nav:/", "仪表盘", true, None::<&str>)?;
    let todo = MenuItem::with_id(app, "nav:/todo", nav_label("待办", c.todo), true, None::<&str>)?;
    let schedule = MenuItem::with_id(
        app,
        "nav:/schedule",
        nav_label("日程", c.schedule),
        true,
        None::<&str>,
    )?;
    let weather = MenuItem::with_id(app, "nav:/weather", "天气", true, None::<&str>)?;
    let pomo_text = pomo_menu_text(c);
    let pomo = MenuItem::with_id(app, "nav:/pomodoro", pomo_text, true, None::<&str>)?;
    let feed = MenuItem::with_id(app, "nav:/feed", nav_label("信息流", c.feed), true, None::<&str>)?;
    let mail = MenuItem::with_id(app, "nav:/mail", nav_label("邮件", c.mail), true, None::<&str>)?;
    let notice = MenuItem::with_id(
        app,
        "nav:/notice",
        nav_label("通知", c.notice),
        true,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "nav:/settings", "设置", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let w_show = MenuItem::with_id(app, "widget:show", "全部显示", true, None::<&str>)?;
    let w_hide = MenuItem::with_id(app, "widget:hide", "全部隐藏", true, None::<&str>)?;
    let w_clear = MenuItem::with_id(app, "widget:clear", "收回全部到仪表盘", true, None::<&str>)?;
    let widgets = Submenu::with_items(
        app,
        "桌面挂件",
        true,
        &[&w_show, &w_hide, &w_clear],
    )?;

    let auto_on = crate::autostart::is_enabled();
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "开机启动",
        true,
        auto_on,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

    Menu::with_items(
        app,
        &[
            &open,
            &sep1,
            &home,
            &todo,
            &schedule,
            &weather,
            &pomo,
            &feed,
            &mail,
            &notice,
            &settings,
            &sep2,
            &widgets,
            &autostart,
            &sep3,
            &quit,
        ],
    )
}

/// 显示并聚焦主窗口（从托盘/菜单/激活事件进来都走这里）。
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// 跳转到某个路由：先把窗口拉出来，再让渲染层切页。
pub fn navigate(app: &AppHandle, to: &str) {
    show_main(app);
    let _ = app.emit("app-navigate", to.to_string());
}

/// 重建菜单 + 角标 + tooltip。计数没变就什么都不做，避免每 30 秒白重建。
/// 从库里取一次计数快照。单独成函数是为了让 State 守卫在本函数内结束，
/// 不把借用带出去（否则稍后在闭包里再借用 app 会编译不过）。
fn snapshot(app: &AppHandle) -> Counts {
    let state = app.state::<AppState>();
    let arc = std::sync::Arc::clone(&state.conn);
    let guard = arc.lock();
    let out = match guard.as_deref() {
        Ok(conn) => counts(conn),
        Err(_) => Counts::default(),
    };
    drop(guard);
    out
}

/// 最近一次托盘图标设置失败的原因（None = 正常）。
/// Windows 只在 Shell_NotifyIcon 失败时给错误码，tray-icon 会把它转成 io 错误，
/// 最典型的是「拒绝访问 (os error 5)」——进程完整性级别低于 explorer.exe 时必然出现
/// （低完整性进程不允许往中完整性的通知区域注册图标）。
static LAST_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn set_last_error(msg: Option<String>) {
    if let Ok(mut slot) = LAST_ERROR.lock() {
        *slot = msg;
    }
}

fn last_error() -> Option<String> {
    LAST_ERROR.lock().ok().and_then(|s| s.clone())
}

pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let state = app.state::<AppState>();
    let c = snapshot(app);
    let menu_sig = c.menu_signature();
    let tip_sig = c.tip_signature();
    let (menu_changed, tip_changed) = {
        let mut last = match state.tray_state.lock() {
            Ok(l) => l,
            Err(_) => return,
        };
        let (menu_changed, tip_changed) = match last.as_ref() {
            Some((m, t)) => (m != &menu_sig, t != &tip_sig),
            None => (true, true),
        };
        if menu_changed || tip_changed {
            *last = Some((menu_sig, tip_sig));
        }
        (menu_changed, tip_changed)
    };
    if !menu_changed && !tip_changed {
        return;
    }
    if menu_changed {
        if let Ok(menu) = build_menu(app, &c) {
            let _ = tray.set_menu(Some(menu));
            state
                .tray_menu_builds
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        // 托盘图标固定用 icons/tray-32.png（从 icon.ico 的 32px 帧导出）：
        // Windows 托盘只有 16~32px，直接用 512px 的窗口图标缩放会糊；未读数走 tooltip 与菜单项。
        // 图标与计数无关，只在菜单重建时顺手确认一次，避免倒计时期间反复重设。
        if let Some(icon) = tray_icon(app) {
            match tray.set_icon(Some(icon)) {
                Ok(()) => set_last_error(None),
                Err(e) => {
                    eprintln!("[tray] 更新托盘图标失败：{}", e);
                    set_last_error(Some(format!("{}", e)));
                }
            }
        }
    }
    if tip_changed {
        let _ = tray.set_tooltip(Some(tooltip(&c)));
    }
    // 任务栏按钮上的数字角标已按产品要求去掉：托盘 tooltip 与菜单项里仍能看到各项计数。
}

/// 给设置页 / 自测用的托盘快照：计数、角标数字、tooltip 与菜单项文案。
pub fn info(app: &AppHandle) -> serde_json::Value {
    let c = snapshot(app);
    let err = last_error();
    serde_json::json!({
        "enabled": app.tray_by_id(TRAY_ID).is_some(),
        "healthy": err.is_none(),
        "error": err,
        "tip": tooltip(&c),
        "menuBuilds": app.state::<AppState>().tray_menu_builds.load(std::sync::atomic::Ordering::Relaxed),
        "pomodoroLabel": pomo_menu_text(&c),
        "counts": {
            "todo": c.todo,
            "schedule": c.schedule,
            "notice": c.notice,
            "feed": c.feed,
            "mail": c.mail,
            "pomodoro": c.pomo.map(|(name, remain)| json!({ "phase": name, "remain": remain })),
        },
        "items": [
            nav_label("待办", c.todo),
            nav_label("日程", c.schedule),
            nav_label("信息流", c.feed),
            nav_label("邮件", c.mail),
            nav_label("通知", c.notice),
        ],
        "autostart": crate::autostart::is_enabled(),
    })
}

/// 重新注册托盘图标：Windows 偶尔会把第三方图标从通知区域弄丢（资源管理器重启、
/// 图标被用户拖进溢出区后不再显示等），设置页给一个自助恢复入口。
pub fn recreate(app: &AppHandle) -> tauri::Result<serde_json::Value> {
    let _ = app.remove_tray_by_id(TRAY_ID);
    init(app)?;
    Ok(info(app))
}

/// 建托盘：菜单点击统一在这里分派。
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let c = snapshot(app);
    let menu = build_menu(app, &c)?;
    let mut builder = tauri::tray::TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip(tooltip(&c))
        .on_menu_event(|app, ev| {
            let id = ev.id().as_ref().to_string();
            match id.as_str() {
                "open" => show_main(app),
                "quit" => app.exit(0),
                "autostart" => {
                    let next = !crate::autostart::is_enabled();
                    if let Err(e) = crate::autostart::set_enabled(next) {
                        eprintln!("[autostart] {} -> {} 失败：{}", !next, next, e);
                    }
                    // 设置页与托盘共用同一份设置字段，两边保持同步
                    let state = app.state::<AppState>();
                    if let Ok(conn) = state.conn.lock() {
                        let _ = crate::domains::settings::handle(
                            &conn,
                            "set",
                            &json!({ "window": { "launchAtLogin": next } }),
                        );
                    }
                    let _ = app.emit("settings-changed", "window");
                    refresh(app);
                }
                "widget:show" => {
                    let _ = crate::domains::widget::handle(app, &app.state::<AppState>(), "showAll", &json!({}));
                }
                "widget:hide" => {
                    let _ = crate::domains::widget::handle(app, &app.state::<AppState>(), "hideAll", &json!({}));
                }
                "widget:clear" => {
                    let _ = crate::domains::widget::handle(app, &app.state::<AppState>(), "removeAll", &json!({}));
                }
                other if other.starts_with("nav:") => navigate(app, &other[4..]),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // 左键切换显示/隐藏，和旧版一致
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("main") {
                    let visible = w.is_visible().unwrap_or(false);
                    if visible && w.is_focused().unwrap_or(false) {
                        let _ = w.hide();
                    } else {
                        show_main(app);
                    }
                }
            }
        });
    // 没有图标＝任务栏上什么都看不见（Windows 允许创建无图标的托盘项，只是不可见），
    // so 图标永远用 tray_icon() 那个兜底链，绝不建空图标。
    let icon = tray_icon(app).or_else(|| app.default_window_icon().cloned());
    match icon {
        Some(icon) => {
            eprintln!(
                "[tray] 创建托盘，图标 {}×{}",
                icon.width(),
                icon.height()
            );
            builder = builder.icon(icon);
        }
        None => eprintln!("[tray] 没有可用的托盘图标，跳过创建"),
    }
    match builder.build(app) {
        Ok(_) => {}
        Err(e) => {
            eprintln!("[tray] 创建托盘失败：{}", e);
            return Err(e);
        }
    }
    // 立刻带上角标（启动时可能已经有未读）
    refresh(app);
    Ok(())
}
