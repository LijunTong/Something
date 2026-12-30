#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// 几件事 · Tauri 2 主进程：单窗口 + 托盘 + 单一 IPC 入口。
mod api;
mod autostart;
mod crypto;
mod db;
mod domains;
mod mail_net;
mod mcp_server;
mod net;
mod rss;
mod update;
mod util;
mod qweather;
mod tray;
mod webview;

use rusqlite::Connection;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

/// MCP 服务的运行期句柄：只在启用时存在，关闭/换端口时先 stop 再置空。
pub struct McpRuntime {
    pub server: Option<mcp_server::Server>,
}

/// `#[derive(Clone)]`：IPC 命令会把整份状态克隆一份丢进阻塞线程池执行，
/// 所以每个字段都得是可克隆的（连接与运行期句柄都已经是 Arc）。
#[derive(Clone)]
pub struct AppState {
    pub conn: Arc<Mutex<Connection>>,
    pub data_dir: PathBuf,
    pub db_file: PathBuf,
    pub schema_version: i64,
    pub mcp: Arc<Mutex<McpRuntime>>,
    /// 「拖出主窗口」监视的停止标志：每次 armDrag 换新的一份
    pub widget_drag: Arc<Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>>,
    /// 上一次托盘计数的签名字符串：不变就不重建菜单与角标
    /// 上一次托盘状态（菜单签名, tooltip 签名）：两者分开比，倒计时只改 tooltip
    pub tray_state: Arc<Mutex<Option<(String, String)>>>,
    /// 托盘菜单重建次数：只给自测用，证明专注倒计时期间不会每秒重建菜单
    pub tray_menu_builds: Arc<std::sync::atomic::AtomicU64>,
}

/// 仓库内 `.data`：debug 构建（`cargo build` / `tauri dev`）的固定数据目录。
/// 编译期就知道仓库位置，所以不依赖 cwd，也不依赖环境变量。
fn dev_data_dir() -> Option<PathBuf> {
    let manifest = PathBuf::from(option_env!("CARGO_MANIFEST_DIR")?);
    let root = manifest.parent().unwrap_or(&manifest);
    Some(root.join(".data"))
}

/// 安装版与 旧版 app.getPath('userData') 一致：Windows 是 %APPDATA%\Something，
/// macOS 是 ~/Library/Application Support/Something。
/// 开发（debug）默认用仓库 `.data`：与安装版数据隔离，也避开受限沙箱对 %APPDATA% 的写限制
/// （那种情况下 SQLite 读得开、一写就报 "attempt to write a readonly database"）。
/// TK_DATA_DIR 仍然优先，可指向任意目录（自测用临时库）。
pub(crate) fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("TK_DATA_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if cfg!(debug_assertions) {
        if let Some(dir) = dev_data_dir() {
            return dir;
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Something");
        }
    }
    match std::env::var("APPDATA") {
        Ok(p) if !p.is_empty() => PathBuf::from(p).join("Something"),
        _ => std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".")),
    }
}

/// 首帧骨架画好后由 index.html 调用：显示主窗口。
/// 窗口在 tauri.conf.json 里是 visible:false，显示时机挪到这里，
/// 用户看到的第一帧就是骨架，而不是一片还没上内容的纯色底。
#[tauri::command]
fn boot_ready(app: tauri::AppHandle) {
    // 无头探针实例（TK_PROBE_HIDDEN=1）不显示窗口，避免抢用户正在用的界面
    if std::env::var("TK_PROBE_HIDDEN").ok().as_deref() == Some("1") {
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// 启动时窗口底色该用深还是浅：设置里存的是「浅色 / 深色 / 跟随系统」，
/// 跟随系统时读注册表的 AppsUseLightTheme（拿不到就按浅色处理）。
fn startup_theme_is_dark(conn: &Connection) -> bool {
    let mode = crate::domains::settings::handle(conn, "all", &json!(null))
        .ok()
        .and_then(|all| {
            all.get("appearance")
                .and_then(|a| a.get("theme"))
                .and_then(|t| t.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "深色".to_string());
    match mode.as_str() {
        "深色" => true,
        "跟随系统" => system_prefers_dark(),
        _ => false,
    }
}

/// 系统是否深色（Windows：HKCU\...\Themes\Personalize\AppsUseLightTheme = 0）。
#[cfg(windows)]
fn system_prefers_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut core::ffi::c_void,
            &mut size,
        )
    };
    // 0 = ERROR_SUCCESS；查不到这个键就当浅色（与 Windows 默认一致）
    rc == 0 && data == 0
}

/// macOS：`defaults read -g AppleInterfaceStyle` 输出 Dark 即深色。
#[cfg(target_os = "macos")]
fn system_prefers_dark() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .map(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .eq_ignore_ascii_case("dark")
        })
        .unwrap_or(false)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_prefers_dark() -> bool {
    false
}

#[cfg(test)]
mod data_dir_tests {
    use super::*;

    /// debug 构建（cargo test / cargo build / tauri dev）必须落在仓库 `.data`，
    /// 不再落到 %APPDATA%\Something —— 受限沙箱里那里只读，一写就报 readonly database。
    #[test]
    fn debug_build_uses_repo_dot_data() {
        let dir = dev_data_dir().expect("编译期应注入 CARGO_MANIFEST_DIR");
        assert_eq!(
            dir.file_name().and_then(|s| s.to_str()),
            Some(".data"),
            "dev_data_dir 应指向 .data，实际 {}",
            dir.display()
        );
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("src-tauri 应有上级目录")
            .to_path_buf();
        assert_eq!(dir, repo.join(".data"));

        if cfg!(debug_assertions) && std::env::var("TK_DATA_DIR").is_err() {
            assert_eq!(data_dir(), repo.join(".data"), "debug 默认数据目录应是仓库 .data");
        }
    }
}

fn main() {
    // WebView2 创建环境前把进程设成 Per-Monitor V2 DPI 感知：
    // 清单里缺 dpiAware 时，Edge 158 的宿主进程会以 E_UNEXPECTED 失败。
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    // 无头探针实例：不注册单实例、不建托盘、不显示窗口，跑完直接退出。
    // 只在测试脚本里设 TK_PROBE_HIDDEN=1 时生效，正常启动行为不变。
    let probe_hidden = std::env::var("TK_PROBE_HIDDEN").ok().as_deref() == Some("1");
    // 全局 panic 兜底：崩溃现场先写进当天的日志，再打到 stderr。
    // release 是 panic=abort，钩子仍会在 abort 之前执行，所以崩溃能留在 <数据目录>/logs/<日期>.log 里。
    let panic_dir = data_dir();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知 panic（payload 不是字符串）".to_string());
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "未知位置".to_string());
        crate::domains::log::note(&panic_dir, "error", "panic", &format!("{} @ {}", msg, at));
        eprintln!("[panic] {} @ {}", msg, at);
    }));
    let mut builder = tauri::Builder::default()
        // 系统 toast 的宿主插件：探针实例也要注册（否则推通知时会 panic），
        // 单实例守卫才是只在正常启动时挂上。
        .plugin(tauri_plugin_notification::init());
    if !probe_hidden {
        // 单实例：开机启动拉起后又手动点图标时，第二个进程立刻退出并把已有窗口拉到前面
        // （否则会出现两个托盘图标、两套挂件，两个进程共用一个库）
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            tray::show_main(app);
        }));
    }
    builder
        .setup(move |app| {
            let dir = data_dir();
            let db_file = dir.join("toolkit.db");
            db::backup_if_needed(&db_file);
            let (conn, applied) = db::open(&db_file)?;
            let ver = db::schema_version(&conn);
            eprintln!("[db] file={:?} version={} applied={:?}", db_file, ver, applied);
            // 先按库里的主题判断深浅：下面给窗口铺底色用，必须早于第一次 show
            let boot_dark = startup_theme_is_dark(&conn);
            // 代理设置要在第一次联网前生效：更新检查、天气、信息流都走 net::get
            if let Ok(all) = crate::domains::settings::handle(&conn, "all", &json!(null)) {
                crate::domains::settings::apply_network(&all);
            }
            let handle = app.handle().clone();
            // 启动基线：本次启动前就存在的未读提醒只登记、不推送（setup 内的连接还没进 AppState）
            crate::domains::notify::baseline(&conn);
            app.manage(AppState {
                conn: Arc::new(Mutex::new(conn)),
                data_dir: dir,
                db_file,
                schema_version: ver,
                mcp: Arc::new(Mutex::new(McpRuntime { server: None })),
                widget_drag: Arc::new(Mutex::new(None)),
                tray_state: Arc::new(Mutex::new(None)),
                tray_menu_builds: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            });

            // 窗口底色 = 页面底色：WebView2 吐出第一帧之前，用户看到的就是这块颜色。
            // 不设时深色系统下是一层黑底、浅色系统白闪；设好后 index.html 的首帧骨架直接接上。
            if let Some(win) = app.get_webview_window("main") {
                let bg = if boot_dark {
                    tauri::window::Color(17, 19, 23, 255) // #111317 深色 --bg（方向 C）
                } else {
                    tauri::window::Color(243, 241, 234, 255) // #f3f1ea 浅色 --bg（方向 C）
                };
                let _ = win.set_background_color(Some(bg));
                // 原生右键菜单由 WebView2 宿主绘制，页面 preventDefault 关不掉；
                // 关掉后右键统一走前端自绘菜单（顶栏一言的「换一句 / 复制」等）
                webview::disable_default_context_menu(&win);
            }

            // 旧 旧版留下的开机启动项先迁到新值名（保住用户原本的意图）
            autostart::migrate_legacy();

            // 托盘：菜单（各功能入口 + 数字角标）+ 角标图标 + 开机启动开关。
            // 无头探针默认不建托盘（不打扰任务栏），需要验证托盘时用 TK_PROBE_TRAY=1 打开。
            let want_tray =
                !probe_hidden || std::env::var("TK_PROBE_TRAY").ok().as_deref() == Some("1");
            if want_tray {
                tray::init(&handle)?;
            } else {
                eprintln!("[tray] 无头探针模式（TK_PROBE_HIDDEN=1）跳过托盘；需要验证时加 TK_PROBE_TRAY=1");
            }

            // MCP 服务：设置里启用过就随应用启动（端口被占用只记录错误，不影响主界面）
            {
                let state = app.state::<AppState>();
                let enabled = {
                    let conn = state.conn.lock().unwrap();
                    crate::domains::mcp::is_enabled(&conn)
                };
                if enabled {
                    let conn = state.conn.lock().unwrap();
                    match crate::domains::mcp::start_on_boot(&state, &conn) {
                        Ok(port) => eprintln!("[mcp] listening on 127.0.0.1:{}", port),
                        Err(e) => eprintln!("[mcp] start failed: {} {}", e.code, e.message),
                    }
                }
            }

            // 关窗/最小化行为跟随设置（设置 → 窗口与启动）：
            // 关闭窗口时最小化到托盘 = 隐藏；取消勾选 = 真正退出（否则托盘里一直留着进程）。
            if let Some(win) = app.get_webview_window("main") {
                let w = win.clone();
                let handle_for_event = app.handle().clone();
                win.on_window_event(move |event| match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        if crate::domains::window::close_to_tray(&handle_for_event) {
                            api.prevent_close();
                            let _ = w.hide();
                        } else {
                            handle_for_event.exit(0);
                        }
                    }
                    // 最大化状态变化告诉渲染层：Shell 的标题栏按钮要跟着换图标
                    // 最小化：按设置决定是缩到任务栏还是收进托盘
                    tauri::WindowEvent::Resized(_) => {
                        if let Ok(max) = w.is_maximized() {
                            let _ = handle_for_event.emit("window-maximized", max);
                        }
                        if w.is_minimized().unwrap_or(false)
                            && crate::domains::window::minimize_to_tray(&handle_for_event)
                        {
                            let _ = w.hide();
                        }
                    }
                    _ => {}
                });
            }

            // 自动备份：启动时先判一次是否到期，之后每 30 分钟再判一次。
            // 单独起线程而不是塞进主线程循环：备份要读全表写文件，卡住界面不可接受。
            {
                let handle_bg = handle.clone();
                std::thread::spawn(move || {
                    let mut first = true;
                    loop {
                        let source = if first { "startup" } else { "timer" };
                        first = false;
                        let state = handle_bg.state::<AppState>();
                        let result = {
                            match state.conn.lock() {
                                Ok(conn) => crate::domains::settings_data::auto_backup_if_due(
                                    &conn,
                                    &state.data_dir,
                                    source,
                                ),
                                Err(_) => json!({ "skipped": "db-busy" }),
                            }
                        };
                        if result.get("created").is_some() {
                            eprintln!("[backup] auto {} ok", source);
                        }
                        std::thread::sleep(std::time::Duration::from_secs(30 * 60));
                    }
                });
            }

            // 开机启动拉起时不弹窗口，直接待在托盘；手动启动也不在这里 show：
            // 这一刻 WebView 还没画出 index.html，先 show 会让用户看到一整块纯色底（窗口底色），
            // 像闪了一下。改由页面在首帧骨架画完后调用 boot_ready 命令显示窗口；
            // 下面留一个兜底，页面脚本因资源错误没跑起来时照样显示。
            // 兜底不能太短：dev 下首次编译依赖后 index.html 首帧要 3 秒左右才画出来，
            // 1.5 秒就 show 会正好卡在「纯色底」那一段，就是用户说的闪一下。
            if !probe_hidden && !std::env::args().any(|a| a == "--autostart") {
                match app.get_webview_window("main") {
                    Some(win) => {
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(6000));
                            if !win.is_visible().unwrap_or(false) {
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        });
                    }
                    None => tray::show_main(&handle),
                }
            }

            // 天气播报：每天 9 / 12 / 17 / 20 点各一次（整点后一分钟内落到通知中心）。
            // 与自动备份分开线程：播报要读缓存/偶尔联网，不能拖慢备份或界面。
            {
                let handle_bg = handle.clone();
                std::thread::spawn(move || loop {
                    let state = handle_bg.state::<AppState>();
                    let sent = match state.conn.lock() {
                        Ok(conn) => crate::domains::weather::broadcast_tick(&handle_bg, &conn).ok().flatten(),
                        Err(_) => None,
                    };
                    if let Some(text) = sent {
                        eprintln!("[weather] broadcast {}", text);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(60));
                });
            }

            // 提醒调度：每分钟扫一次通知中心的派生条目（日程临近、待办逾期、重要邮件），
            // 没推过的才推（去重 12 小时），按设置决定走浮层还是系统 toast。
            {
                let handle_bg = handle.clone();
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    let state = handle_bg.state::<AppState>();
                    let conn = state.conn.lock();
                    if let Ok(conn) = conn {
                        let n = crate::domains::notify::scan(&handle_bg, &conn);
                        if n > 0 {
                            eprintln!("[notify] pushed {}", n);
                        }
                    }
                });
            }

            // 邮件自动同步：按设置里的 mail.autoSyncMin 到点拉所有启用账户（0 = 关闭）。
            // 每 30 秒对一次表，改频率下一轮即生效；读计划/落库各自短持锁，IMAP 握手在锁外，
            // 与邮件页手动同步走同一条 sync_prepare → sync_fetch → sync_store 链路。
            {
                let handle_bg = handle.clone();
                std::thread::spawn(move || {
                    // 启动 30 秒后先拉一次（用户刚打开应用就能看到新邮件），此后按间隔走。
                    let mut next = std::time::Instant::now() + std::time::Duration::from_secs(30);
                    // 记住上次读到的间隔：值一变就把 next 按新间隔重排，改频率不必等旧周期走完。
                    let mut last_minutes: Option<i64> = None;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(30));
                        let state = handle_bg.state::<AppState>();
                        let minutes = match state.conn.lock() {
                            Ok(conn) => crate::domains::settings::mail_auto_sync_min(&conn),
                            Err(_) => continue,
                        };
                        if minutes <= 0 {
                            // 关闭期间不攒欠账：重新打开时还是从「下一轮 30 秒后」算起
                            last_minutes = Some(0);
                            next = std::time::Instant::now() + std::time::Duration::from_secs(30);
                            continue;
                        }
                        let now = std::time::Instant::now();
                        // 第一次读到间隔时沿用启动时排的 30 秒；之后值变化立即重排。
                        // 从「关闭」重新打开时仍按 30 秒后跑，不攒欠账。
                        let changed = last_minutes.map(|m| m != minutes).unwrap_or(false);
                        if changed {
                            let wait = if last_minutes == Some(0) {
                                std::time::Duration::from_secs(30)
                            } else {
                                std::time::Duration::from_secs(minutes as u64 * 60)
                            };
                            next = now + wait;
                        }
                        last_minutes = Some(minutes);
                        if now < next {
                            continue;
                        }
                        next = now + std::time::Duration::from_secs(minutes as u64 * 60);
                        // 同步前的 sent_at 水位：同步完只把晚于它的收件箱未读算作新邮件。
                        let since = match state.conn.lock() {
                            Ok(conn) => crate::domains::mail_notify::watermark(&conn),
                            Err(_) => continue,
                        };
                        let (added, updated, failed) = crate::mail_net::auto_sync_all(state.inner(), 50);
                        if failed.is_empty() {
                            if added + updated > 0 {
                                crate::domains::log::note(&state.data_dir, "info", "mail", &format!("自动同步：新增 {} 封、更新 {} 封", added, updated));
                            }
                        } else {
                            let why = failed.iter().map(|(id, e)| format!("{} {}", id, e)).collect::<Vec<_>>().join("；");
                            crate::domains::log::note(&state.data_dir, "warn", "mail", &format!("自动同步：新增 {} 封、更新 {} 封，{} 个账户失败：{}", added, updated, failed.len(), why));
                        }
                        if added + updated > 0 {
                            let _ = handle_bg.emit("data-changed", json!({ "domain": "mail", "action": "sync", "at": crate::db::now_ms() }));
                        }
                        // 有新邮件就按通知设置提醒一次（免打扰、模块开关、隐私摘要由 notify::push 判断）。
                        if added > 0 {
                            if let Ok(conn) = state.conn.lock() {
                                let _ = crate::domains::mail_notify::notify_new(Some(&handle_bg), &conn, since);
                            }
                        }
                    }
                });
            }

            // 托盘每秒对齐一次：番茄钟专注中要逐秒倒数，
            // 计数没变时 refresh 会走早退（只比一个字符串），空转成本可忽略。
            {
                let handle_bg = handle.clone();
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    tray::refresh(&handle_bg);
                });
            }

            // 恢复上次钉在桌面的挂件（坐标越界顺手夹回来）
            let restored = crate::domains::widget::restore_all(&handle);
            if restored > 0 {
                eprintln!("[widget] restored {}", restored);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api::api_call, boot_ready])
        .build(tauri::generate_context!())
        .expect("Tauri 应用启动失败")
        .run(|app, event| {
            // macOS：关闭到托盘（或隐藏）后点 Dock 图标重新激活应用时，若没有可见窗口就把主窗口拉出来。
            // 不处理的话点 Dock 图标没有任何反应，只能从托盘菜单恢复。
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
            {
                if !has_visible_windows {
                    tray::show_main(app);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
