// 系统域：版本信息、外链/目录打开、更新检查占位。
use crate::db::{self, ApiError};
use serde_json::{json, Value};

/// 用 ShellExecuteW 打开外部目标（网址 / 文件 / 目录）。
///
/// 不用 `cmd /C start` 与 `explorer` 的原因：
/// - `cmd start` 会把命令行的 `&` 当命令分隔符，带查询参数的网址（`?a=1&b=2`）会被截断甚至报错，
///   而 `spawn()` 只看进程有没有起来，永远返回成功，于是变成静默失败；
/// - `explorer <文件>` 对文件不会调用默认程序（实测打开的是「文档」目录），对目录也不稳定。
/// ShellExecuteW 是资源管理器双击的同一个入口，三类目标都能正确处理，失败还能拿到错误码。
#[cfg(windows)]
fn shell_open(target: &str) -> Result<(), ApiError> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let verb = wide("open");
    let file = wide(target);
    // SAFETY: 两个指针都指向以 NUL 结尾的 UTF-16 缓冲，生命周期覆盖本次调用；
    // 父窗口传空表示不指定属主窗口，参数/目录传空沿用系统默认。
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute 的返回值 > 32 才算成功，其余是错误码
    if ret as isize > 32 {
        Ok(())
    } else {
        Err(ApiError::new(
            "SHELL_OPEN_FAILED",
            format!("系统拒绝打开「{}」（ShellExecute 返回 {}）", target, ret as isize),
        ))
    }
}

#[cfg(not(windows))]
fn shell_open(target: &str) -> Result<(), ApiError> {
    Err(ApiError::not_migrated(&format!("system:open {}", target)))
}

pub fn handle(app: &tauri::AppHandle, state: &crate::AppState, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "info" => Ok(json!({
            "appVersion": app.package_info().version.to_string(),
            "version": app.package_info().version.to_string(),
            "platform": "win32",
            "arch": "x64",
            "engine": "tauri",
            "electronVersion": null,
            "dataDir": state.data_dir.to_string_lossy(),
            "dbFile": state.db_file.to_string_lossy(),
            "schemaVersion": state.schema_version,
        })),
        "ping" => Ok(json!("pong")),
        "openExternal" => {
            let url = db::s(p, "url").ok_or_else(|| ApiError::invalid("url 必填"))?;
            shell_open(&url)?;
            Ok(json!(true))
        }
        "openPath" => {
            let path = db::s(p, "path").ok_or_else(|| ApiError::invalid("path 必填"))?;
            shell_open(&path)?;
            Ok(json!(true))
        }
        "chooseDir" => Err(ApiError::not_migrated("system:chooseDir")),
        "checkUpdate" => {
            let current = app.package_info().version.to_string();
            crate::update::check(&current)
        }
        "updateStatus" => Ok(crate::update::status()),
        "downloadUpdate" => {
            let version = db::s(p, "version").unwrap_or_else(|| app.package_info().version.to_string());
            let url = db::s(p, "url").ok_or_else(|| {
                ApiError::new("ASSET_MISSING", "没有拿到安装包下载地址，请到发布页手动下载")
            })?;
            crate::update::download(app.clone(), &version, &url)
        }
        "installUpdate" => crate::update::install(app),
        "snoozeUpdate" => {
            let version = db::s(p, "version").unwrap_or_default();
            let until = p.get("until").and_then(|v| v.as_i64()).unwrap_or(0);
            let conn = state.conn.lock().map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
            crate::update::snooze(&conn, &version, until)
        }
        // 开机启动的唯一事实源是注册表 Run 项，设置页只做展示与写入口
        "setLaunchAtLogin" => {
            let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            crate::autostart::set_enabled(enabled)
                .map_err(|e| ApiError::new("AUTOSTART_FAILED", e))?;
            Ok(json!(enabled))
        }
        "loginItemEnabled" => Ok(json!(crate::autostart::is_enabled())),
        "trayInfo" => Ok(crate::tray::info(app)),
        // 托盘图标在任务栏上丢失时重建（菜单与角标一起刷新）
        "trayRecreate" => crate::tray::recreate(app)
            .map_err(|e| ApiError::new("TRAY_FAILED", format!("重建托盘失败：{}", e))),
        "trayHint" => Ok(json!(true)),
        other => {
            let _ = app;
            Err(ApiError::not_migrated(&format!("system:{}", other)))
        }
    }
}
