// 日志域：写到 <userData>/logs/YYYY-MM-DD.log，字段与 Electron 版 logger 对齐。
use crate::db;
use crate::db::ApiError;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;

fn log_dir(state: &crate::AppState) -> PathBuf {
    let dir = state.data_dir.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 把毫秒时间戳换成 YYYY-MM-DD（不引入 chrono）。非 Windows 平台没有 GetLocalTime，退化成 UTC。
#[cfg(not(windows))]
fn ymd(ms: i64) -> String {
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let mut z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    z = doe;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", year, m, d)
}

/// 本地日期（YYYY-MM-DD）：日志按用户看到的「今天」切文件。
/// ymd() 走的是 UTC 天数，本机 UTC+8 凌晨 0–8 点会写成前一天，所以这里取系统本地时间。
#[cfg(windows)]
fn local_ymd() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
    }
}

#[cfg(not(windows))]
fn local_ymd() -> String {
    ymd(db::now_ms())
}

fn today_file(state: &crate::AppState) -> PathBuf {
    log_dir(state).join(format!("{}.log", local_ymd()))
}

fn append(state: &crate::AppState, level: &str, scope: &str, message: &str) -> Result<(), ApiError> {
    // 与 note() 走同一个落盘函数：多行（带 stack 的异常）折成一行，保证一天一个文件、一行一条。
    write_line(&log_dir(state), level, scope, message);
    Ok(())
}

/// 主进程内部模块直接落日志（不经 IPC），文件与格式和 handle 的 write/error 一致。
/// 用于那些不该把错误抛到界面、但出问题时必须能查的路径（例如订阅源抓取失败）。
pub fn note(data_dir: &std::path::Path, level: &str, scope: &str, message: &str) {
    write_line(&data_dir.join("logs"), level, scope, message);
}

/// 写一行到 <dir>/<本地日期>.log；单条日志里的换行折成 ↵，保证一天一个文件、一行一条。
fn write_line(dir: &std::path::Path, level: &str, scope: &str, message: &str) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join(format!("{}.log", local_ymd()));
    let flat = message.replace("\r\n", " ").replace('\n', " ↵ ");
    let line = format!("{} [{}] {} {}\n", db::now_ms(), level, scope, flat);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn pick<'a>(p: &'a Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(v) = p.get(*k) {
            match v {
                Value::String(s) => return s.clone(),
                Value::Null => {}
                other => return other.to_string(),
            }
        }
    }
    String::new()
}

pub fn handle(state: &crate::AppState, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "write" => {
            append(state, "info", &pick(p, &["scope", "domain"]), &pick(p, &["message", "msg", "text"]))?;
            Ok(serde_json::json!(true))
        }
        "error" => {
            // 前端 exception() 会带上 stack / info / location：整条落盘，否则只有一句 message 定位不到。
            let mut msg = pick(p, &["message", "msg", "text"]);
            for (key, tag) in [("info", "info"), ("location", "at"), ("stack", "stack")] {
                let v = pick(p, &[key]);
                if !v.trim().is_empty() {
                    msg.push_str(&format!(" | {}={}", tag, v));
                }
            }
            append(state, "error", &pick(p, &["scope", "domain"]), &msg)?;
            Ok(serde_json::json!(true))
        }
        "path" => Ok(serde_json::json!(today_file(state).to_string_lossy())),
        "files" => {
            let dir = log_dir(state);
            let mut out: Vec<String> = Vec::new();
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    if let Some(name) = e.file_name().to_str() {
                        out.push(name.to_string());
                    }
                }
            }
            out.sort();
            Ok(serde_json::json!(out))
        }
        other => Err(ApiError::not_migrated(&format!("log:{}", other))),
    }
}
