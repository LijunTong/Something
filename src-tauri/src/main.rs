#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// 几件事 · Tauri 2 主进程：单窗口 + 托盘 + 单一 IPC 入口。
mod api;
mod db;
mod domains;
mod mail_net;
mod mcp_server;
mod net;
mod rss;
mod update;
mod util;
mod qweather;

use rusqlite::Connection;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

/// MCP 服务的运行期句柄：只在启用时存在，关闭/换端口时先 stop 再置空。
pub struct McpRuntime {
    pub server: Option<mcp_server::Server>,
}

pub struct AppState {
    pub conn: Arc<Mutex<Connection>>,
    pub data_dir: PathBuf,
    pub db_file: PathBuf,
    pub schema_version: i64,
    pub mcp: Mutex<McpRuntime>,
    /// 「拖出主窗口」监视的停止标志：每次 armDrag 换新的一份
    pub widget_drag: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
}

/// 与 Electron 版 app.getPath('userData') 一致：%APPDATA%\Something。
/// 开发/自测时可用 TK_DATA_DIR 指向仓库内 `.data`（与 Electron 未打包时同一目录），不污染用户数据。
fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("TK_DATA_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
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

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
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
    tauri::Builder::default()
        .setup(|app| {
            let dir = data_dir();
            let db_file = dir.join("toolkit.db");
            db::backup_if_needed(&db_file);
            let (conn, applied) = db::open(&db_file)?;
            let ver = db::schema_version(&conn);
            eprintln!("[db] file={:?} version={} applied={:?}", db_file, ver, applied);
            let handle = app.handle().clone();
            app.manage(AppState {
                conn: Arc::new(Mutex::new(conn)),
                data_dir: dir,
                db_file,
                schema_version: ver,
                mcp: Mutex::new(McpRuntime { server: None }),
                widget_drag: Mutex::new(None),
            });

            // 托盘：左键显示主窗口，右键出菜单。
            let show_item = MenuItem::with_id(&handle, "show", "显示主窗口", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(&handle, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(&handle, &[&show_item, &quit_item])?;
            if let Some(icon) = app.default_window_icon().cloned() {
                let _ = TrayIconBuilder::with_id("something-tray")
                    .icon(icon)
                    .tooltip("几件事")
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app, ev| match ev.id().as_ref() {
                        "show" => show_main(app),
                        "quit" => app.exit(0),
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            show_main(tray.app_handle());
                        }
                    })
                    .build(&handle);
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

            // 关闭窗口不退出：隐藏到托盘。
            if let Some(win) = app.get_webview_window("main") {
                let w = win.clone();
                let handle_for_event = app.handle().clone();
                win.on_window_event(move |event| match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                    // 最大化状态变化告诉渲染层：Shell 的标题栏按钮要跟着换图标
                    tauri::WindowEvent::Resized(_) => {
                        if let Ok(max) = w.is_maximized() {
                            let _ = handle_for_event.emit("window-maximized", max);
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

            // 恢复上次钉在桌面的挂件（坐标越界顺手夹回来）
            let restored = crate::domains::widget::restore_all(&handle);
            if restored > 0 {
                eprintln!("[widget] restored {}", restored);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api::api_call])
        .run(tauri::generate_context!())
        .expect("Tauri 应用启动失败");
}
