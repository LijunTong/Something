// 版本检查与自动更新（对齐 electron/services/update.cjs）。
// 发布来源固定为 GitHub 的 latest release；下载走 https 白名单，安装器以 /S 静默启动。
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use crate::db::ApiError;

const OWNER_REPO: &str = "LijunTong/Something";
const REPO_URL: &str = "https://github.com/LijunTong/Something";
const RELEASES_URL: &str = "https://github.com/LijunTong/Something/releases";
const LATEST_API: &str = "https://api.github.com/repos/LijunTong/Something/releases/latest";
const MIN_ASSET_BYTES: u64 = 1024 * 1024;

/// 换代包提示：与 Electron 1.0.7 的守卫文案一致，避免静默跨代安装。
const MIGRATION_NOTE: &str = "【需要手动安装】本版更换了桌面框架，安装包从约 83MB 降到约 10MB。为安全起见不再自动下载安装，请点\"在 GitHub 查看\"手动下载安装包；安装过程会自动卸载旧版，本地数据在 %APPDATA%\\Something，不会丢失。";

#[derive(Clone)]
struct Job {
    state: String,
    version: Option<String>,
    percent: u32,
    received: u64,
    total: u64,
    message: Option<String>,
    file: Option<String>,
}

static JOB: Mutex<Job> = Mutex::new(Job {
    state: String::new(),
    version: None,
    percent: 0,
    received: 0,
    total: 0,
    message: None,
    file: None,
});

fn job_idle() -> Job {
    Job {
        state: "idle".into(),
        version: None,
        percent: 0,
        received: 0,
        total: 0,
        message: None,
        file: None,
    }
}

pub fn status() -> Value {
    let job = match JOB.lock() {
        Ok(j) => j.clone(),
        Err(_) => job_idle(),
    };
    let state = if job.state.is_empty() { "idle".to_string() } else { job.state.clone() };
    let mut out = json!({
        "state": state,
        "version": job.version,
        "percent": job.percent,
        "received": job.received,
        "total": job.total
    });
    if let Some(m) = job.message {
        out["message"] = json!(m);
    }
    if let Some(f) = job.file {
        out["file"] = json!(f);
    }
    out
}

fn set_job(job: Job) {
    if let Ok(mut slot) = JOB.lock() {
        *slot = job;
    }
}

fn emit(app: &tauri::AppHandle, payload: &Value) {
    use tauri::Emitter;
    let _ = app.emit("update-progress", payload.clone());
}

/// 版本号归一：'v1.0.0' / '1.0.0-beta.1' → (数值段, 预发布标记)。
fn parse_version(v: &str) -> Option<(Vec<i64>, String)> {
    let text = v.trim().trim_start_matches(['v', 'V']);
    if text.is_empty() {
        return None;
    }
    let (core, pre) = match text.find('-') {
        Some(i) => (&text[..i], text[i + 1..].to_string()),
        None => (text, String::new()),
    };
    let mut nums = Vec::new();
    for seg in core.split('.') {
        let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
        nums.push(digits.parse::<i64>().unwrap_or(0));
    }
    if nums.is_empty() {
        return None;
    }
    Some((nums, pre))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let (l, lp) = match parse_version(latest) {
        Some(v) => v,
        None => return false,
    };
    let (c, cp) = match parse_version(current) {
        Some(v) => v,
        None => return false,
    };
    let n = l.len().max(c.len());
    for i in 0..n {
        let a = *l.get(i).unwrap_or(&0);
        let b = *c.get(i).unwrap_or(&0);
        if a != b {
            return a > b;
        }
    }
    // 同版本时：稳定版 > 预发布版
    lp.is_empty() && !cp.is_empty()
}

/// 换代包判定：当前仍是 1.x（Electron 时代）而目标已是 2.x（Tauri）。
/// 只看目标版本会把 2.0.0 → 2.0.1 这种同代小版本也判成换代，所以必须两边都比。
pub fn is_generation_shift(current: &str, latest: &str) -> bool {
    let (Some((cur, _)), Some((lat, _))) = (parse_version(current), parse_version(latest)) else {
        return false;
    };
    cur.first().copied().unwrap_or(0) < 2 && lat.first().copied().unwrap_or(0) >= 2
}

/// 安装包命名打分。两代产物并存：
/// - Electron 时代：`Something-Setup-1.2.3.exe`
/// - Tauri 时代：`Something_2.0.1_x64-setup.exe`
fn asset_score(name: &str, version: &str) -> i64 {
    let lower = name.to_ascii_lowercase();
    let ver = version.to_ascii_lowercase();
    let mut score = 0i64;
    if !ver.is_empty() && lower.contains(&ver) {
        score += 40;
    }
    if lower.contains("setup") || lower.contains("installer") {
        score += 30;
    }
    if lower.contains("x64") || lower.contains("amd64") {
        score += 10;
    }
    // 明确排除的平台/形态
    if lower.contains("arm64") || lower.contains("aarch64") || lower.contains("ia32") || lower.contains("x86-") {
        return -1;
    }
    if lower.contains("portable") || lower.contains(".msi") {
        return -1;
    }
    score
}

fn pick_asset(rel: &Value, version: &str) -> Option<Value> {
    let assets = rel.get("assets").and_then(|v| v.as_array())?;
    let mut best: Option<(i64, &Value)> = None;
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if !name.to_ascii_lowercase().ends_with(".exe") {
            continue;
        }
        let score = asset_score(name, version);
        if score < 0 {
            continue;
        }
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, a));
        }
    }
    best.map(|(_, a)| {
        json!({
            "name": a.get("name").cloned().unwrap_or(Value::Null),
            "size": a.get("size").cloned().unwrap_or(Value::Null),
            "url": a.get("browser_download_url").cloned().unwrap_or(Value::Null)
        })
    })
}

fn fetch_latest(current: &str) -> Result<Option<Value>, ApiError> {
    let ua = format!("Something/{}", current);
    let headers = [("User-Agent", ua.as_str()), ("Accept", "application/vnd.github+json")];
    let mut resp = crate::net::get(LATEST_API, &headers, 8000)?;
    // GitHub 接口按出口 IP 限流：代理出口常被别的用户跑满（403/429），直连的配额是独立的。
    // 只在确实走了代理时才回退直连，避免代理本身是被墙环境下唯一可用通道时白等一次。
    if (resp.status == 403 || resp.status == 429) && crate::net::proxy_in_use(LATEST_API) {
        crate::domains::log::note(
            &crate::data_dir(),
            "warn",
            "update",
            &format!("GitHub 接口 HTTP {}（代理出口被限流），回退直连重试", resp.status),
        );
        resp = crate::net::get_direct(LATEST_API, &headers, 8000)?;
    }
    if resp.status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&resp.status) {
        return Err(ApiError::new(
            &format!("HTTP_{}", resp.status),
            &format!("GitHub 返回 HTTP {}", resp.status),
        ));
    }
    let json: Value = serde_json::from_str(&resp.body)
        .map_err(|_| ApiError::new("BAD_JSON", "GitHub 返回的不是 JSON"))?;
    Ok(Some(json))
}

pub fn check(current: &str) -> Result<Value, ApiError> {
    let mut out = json!({
        "current": current,
        "latest": Value::Null,
        "hasUpdate": false,
        "migrated": false,
        "url": RELEASES_URL,
        "repo": REPO_URL,
        "name": Value::Null,
        "publishedAt": Value::Null,
        "notes": "",
        "asset": Value::Null,
        "noRelease": false,
        "checkedAt": crate::util::now_ms()
    });
    let rel = match fetch_latest(current)? {
        Some(r) => r,
        None => {
            out["noRelease"] = json!(true);
            return Ok(out);
        }
    };
    let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    let latest = tag.trim_start_matches(['v', 'V']).to_string();
    out["latest"] = json!(latest);
    out["name"] = json!(rel.get("name").and_then(|v| v.as_str()).unwrap_or(tag));
    out["publishedAt"] = rel.get("published_at").cloned().unwrap_or(Value::Null);
    out["url"] = json!(rel.get("html_url").and_then(|v| v.as_str()).unwrap_or(RELEASES_URL));
    let body: String = rel
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(4000)
        .collect();
    let has_update = is_newer(&latest, current);
    out["hasUpdate"] = json!(has_update);
    let migrated = is_generation_shift(current, &latest);
    out["migrated"] = json!(migrated);
    if migrated {
        // 换代包：只提示有新版本，不给可安装资产
        out["asset"] = Value::Null;
        out["notes"] = json!(if body.is_empty() {
            MIGRATION_NOTE.to_string()
        } else {
            format!("{}\n\n{}", MIGRATION_NOTE, body)
        });
    } else {
        out["notes"] = json!(body);
        out["asset"] = if has_update {
            pick_asset(&rel, &latest).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
    }
    Ok(out)
}

fn safe_version(v: &str) -> String {
    let cleaned: String = v.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-').collect();
    if cleaned.is_empty() {
        "latest".into()
    } else {
        cleaned
    }
}

fn update_dir() -> PathBuf {
    let base = std::env::temp_dir();
    base.join("something-update")
}

fn host_allowed(url: &str) -> bool {
    let allowed = [
        "github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "api.github.com",
    ];
    let stripped = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let host = stripped.split('/').next().unwrap_or("").split(':').next().unwrap_or("");
    url.starts_with("https://") && allowed.iter().any(|h| host == *h || host.ends_with(&format!(".{}", h)))
}

/// 下载安装包到临时目录，进度通过 update-progress 事件推给前端。
pub fn download(app: tauri::AppHandle, version: &str, url: &str) -> Result<Value, ApiError> {
    if !host_allowed(url) {
        return Err(ApiError::new("HOST_REJECTED", "安装包地址不在允许的下载域内"));
    }
    {
        let current = JOB.lock().map(|j| j.clone()).unwrap_or_else(|_| job_idle());
        if current.state == "downloading" {
            return Err(ApiError::new("BUSY", "已有下载任务在进行"));
        }
    }
    let dir = update_dir();
    std::fs::create_dir_all(&dir).ok();
    let file = dir.join(format!("Something-Setup-{}.exe", safe_version(version)));
    let version = version.to_string();
    let version_for_job = version.clone();
    let url = url.to_string();
    let target = file.clone();
    let app2 = app.clone();

    set_job(Job {
        state: "downloading".into(),
        version: Some(version.clone()),
        percent: 0,
        received: 0,
        total: 0,
        message: None,
        file: None,
    });
    emit(&app, &status());

    std::thread::spawn(move || {
        let result = do_download(&app2, &url, &target);
        match result {
            Ok(total) => {
                let mut job = job_idle();
                job.state = "ready".into();
                job.version = Some(version);
                job.percent = 100;
                job.received = total;
                job.total = total;
                job.file = Some(target.to_string_lossy().to_string());
                set_job(job);
                emit(&app2, &status());
            }
            Err(e) => {
                // 失败原因落一行日志：弹窗关掉后前端就查不到了，事后只能靠日志复盘
                crate::domains::log::note(
                    &crate::data_dir(),
                    "error",
                    "update",
                    &format!("下载 {} 失败：{}", version, e.message),
                );
                let mut job = job_idle();
                // 状态名用 error，对齐前端契约（src/types/api.d.ts 的 state 联合类型）：
                // 之前发 "failed"，applyProgress 认不出来，会把进度静默复位成 idle。
                job.state = "error".into();
                job.version = Some(version);
                job.message = Some(e.message);
                set_job(job);
                emit(&app2, &status());
            }
        }
    });

    Ok(json!({ "started": true, "state": "downloading", "version": version_for_job }))
}

fn do_download(app: &tauri::AppHandle, url: &str, target: &PathBuf) -> Result<u64, ApiError> {
    // 不要用 .timeout()：它算的是整个请求（含读完 body）的总时长，5MB 安装包在慢网下
    // 会被拦腰掐断。这里只限制单次读，只要数据还在流动就不判失败。
    let resp = crate::net::apply_proxy(
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(60)),
        url,
    )
    .build()
    .get(url)
        .set("User-Agent", "Something/update")
        .set("Accept", "application/octet-stream")
        .call()
        .map_err(|e| ApiError::new("NETWORK", &format!("下载失败：{}", e)))?;
    let total: u64 = resp
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if total > 0 && total < MIN_ASSET_BYTES {
        return Err(ApiError::new("ASSET_TOO_SMALL", "安装包体积异常，已中止下载"));
    }
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(target)
        .map_err(|e| ApiError::new("IO_ERROR", &format!("无法写入安装包：{}", e)))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut received: u64 = 0;
    let mut last_emit = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| ApiError::new("NETWORK", &format!("下载中断：{}", e)))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| ApiError::new("IO_ERROR", &format!("写入安装包失败：{}", e)))?;
        received += n as u64;
        let percent = if total > 0 { ((received * 100) / total) as u32 } else { 0 };
        if received - last_emit > 256 * 1024 || percent >= 100 {
            last_emit = received;
            if let Ok(mut job) = JOB.lock() {
                job.percent = percent;
                job.received = received;
                job.total = total;
            }
            emit(app, &status());
        }
    }
    file.flush().ok();
    // 校验 MZ 头，避免把错误页当安装包
    let mut head = [0u8; 2];
    if let Ok(mut f) = std::fs::File::open(target) {
        if f.read_exact(&mut head).is_ok() && &head != b"MZ" {
            return Err(ApiError::new("BAD_ASSET", "下载内容不是可执行文件"));
        }
    }
    Ok(received)
}

/// 静默启动下载好的安装包（NSIS /S），随后退出当前进程由安装器接管。
/// 必须先让本进程退出：NSIS 要覆盖 `Something.exe`，文件被占用时静默安装会卡在「请关闭应用」。
pub fn install(app: &tauri::AppHandle) -> Result<Value, ApiError> {
    let file = {
        let job = JOB.lock().map(|j| j.clone()).unwrap_or_else(|_| job_idle());
        if job.state != "ready" {
            return Err(ApiError::new("NOT_READY", "没有已下载完成的安装包"));
        }
        job.file.ok_or_else(|| ApiError::new("NOT_READY", "没有已下载完成的安装包"))?
    };
    let path = PathBuf::from(&file);
    if !path.exists() {
        return Err(ApiError::new("FILE_MISSING", "安装包文件不存在，请重新下载"));
    }
    launch_installer(&path)?;
    // 留一点时间让 IPC 把成功回执送到前端，再退出；安装器自己会继续跑
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        handle.exit(0);
    });
    Ok(json!({ "started": true, "file": file }))
}

/// 启动安装包。
///
/// 安装包是 perMachine 的 NSIS：清单里要求管理员权限，`CreateProcess` 会直接以
/// 740（ERROR_ELEVATION_REQUIRED）失败，必须走 ShellExecute 的 "runas" 才会弹 UAC。
/// 这里用 ShellExecute 而不是 Command::spawn，就是为了让用户有机会授权——
/// 否则点「立即安装」只会静默失败，看起来像「不会更新」。
#[cfg(windows)]
fn launch_installer(path: &std::path::Path) -> Result<(), ApiError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    let file = wide(&path.to_string_lossy());
    let verb = wide("runas");
    // NSIS 参数（与 tauri-bundler 的 installer.nsi 对齐）：
    //   /S      静默安装
    //   /UPDATE 更新模式（自动关闭页、跳过快捷方式重建）
    //   /R      静默/被动安装结束后重新启动应用——没有它，安装完就什么都不发生
    // 旧代码传的是 "--updated --force-run"，NSIS 只认 /S，安装器既不进更新模式也不会重启应用，
    // 表现就是「下载完点安装，程序退出后不再回来」。
    let params = wide("/S /UPDATE /R");
    // SAFETY: 缓冲区都以 NUL 结尾且在本调用期间存活；ShellExecuteW 只读取它们。
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    // ShellExecuteW 的约定：返回值 <= 32 表示失败，> 32 表示成功
    if code > 32 {
        return Ok(());
    }
    // 5 = SE_ERR_ACCESSDENIED（UAC 里点了「否」），1223 = ERROR_CANCELLED
    if code == 5 || code == 1223 {
        return Err(ApiError::new(
            "ELEVATION_CANCELLED",
            "安装需要管理员权限，UAC 授权被取消；重试时请在弹窗里点「是」",
        ));
    }
    Err(ApiError::new(
        "SPAWN_FAILED",
        &format!("无法启动安装包（ShellExecute 返回 {}）", code),
    ))
}

#[cfg(not(windows))]
fn launch_installer(path: &std::path::Path) -> Result<(), ApiError> {
    std::process::Command::new(path)
        .args(["/S", "/UPDATE", "/R"])
        .spawn()
        .map_err(|e| ApiError::new("SPAWN_FAILED", &format!("无法启动安装包：{}", e)))?;
    Ok(())
}

/// 忽略某个版本 / 暂缓提醒：写进 settings.update。
pub fn snooze(conn: &rusqlite::Connection, version: &str, until: i64) -> Result<Value, ApiError> {
    let mut cfg = crate::net::setting_json(conn, "update");
    cfg["snoozeUntil"] = json!(until);
    cfg["ignored"] = json!(version);
    crate::db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key, value, updated_at) VALUES ('update', ?, ?)",
        &[crate::db::arg(Some(cfg.to_string())), crate::db::argi(Some(crate::util::now_ms()))],
    )?;
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("1.0.6", "1.0.5"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.0.5", "1.0.6"));
        assert!(!is_newer("1.0.6", "1.0.6"));
        assert!(is_newer("v1.2.0", "1.1.9"));
        assert!(is_newer("1.0.0", "1.0.0-beta.1"));
        assert!(!is_newer("", "1.0.0"));
    }

    #[test]
    fn generation_shift() {
        // 1.x（Electron）→ 2.x（Tauri）：换代，只能手动装
        assert!(is_generation_shift("1.0.8", "2.0.0"));
        assert!(is_generation_shift("1.9.9", "v2.0.1"));
        // 2.x → 2.x：同代，正常下载安装
        assert!(!is_generation_shift("2.0.0", "2.0.1"));
        assert!(!is_generation_shift("2.0.1", "2.1.0"));
        // 解析不了时按非换代处理
        assert!(!is_generation_shift("", "2.0.1"));
        assert!(!is_generation_shift("2.0.0", ""));
    }

    #[test]
    fn asset_pick_and_host_guard() {
        let rel = serde_json::json!({
            "assets": [
                { "name": "Something-Setup-2.0.0.exe", "size": 4311815, "browser_download_url": "https://github.com/x/y/releases/download/v2.0.0/Something-Setup-2.0.0.exe" },
                { "name": "something_2.0.0_x64-setup.exe", "size": 4227697, "browser_download_url": "https://github.com/x/y/releases/download/v2.0.0/a.exe" },
                { "name": "notes.txt", "size": 10, "browser_download_url": "https://github.com/x/y/releases/download/v2.0.0/notes.txt" }
            ]
        });
        let picked = pick_asset(&rel, "2.0.0").expect("应挑到 exe");
        assert_eq!(picked["name"], serde_json::json!("something_2.0.0_x64-setup.exe"));
        assert!(host_allowed("https://github.com/x/y/releases/download/v2.0.0/a.exe"));
        assert!(host_allowed("https://objects.githubusercontent.com/abc"));
        assert!(!host_allowed("http://github.com/a.exe"));
        assert!(!host_allowed("https://evil.example.com/a.exe"));
    }
}
