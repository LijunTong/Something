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

/// 把毫秒时间戳换成 YYYY-MM-DD（不引入 chrono）。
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

fn today_file(state: &crate::AppState) -> PathBuf {
    log_dir(state).join(format!("{}.log", ymd(db::now_ms())))
}

fn append(state: &crate::AppState, level: &str, scope: &str, message: &str) -> Result<(), ApiError> {
    let path = today_file(state);
    let line = format!("{} [{}] {} {}\n", db::now_ms(), level, scope, message);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| ApiError::new("LOG_OPEN_FAILED", e.to_string()))?;
    f.write_all(line.as_bytes()).map_err(|e| ApiError::new("LOG_WRITE_FAILED", e.to_string()))?;
    Ok(())
}

/// 主进程内部模块直接落日志（不经 IPC），文件与格式和 handle 的 write/error 一致。
/// 用于那些不该把错误抛到界面、但出问题时必须能查的路径（例如订阅源抓取失败）。
pub fn note(data_dir: &std::path::Path, level: &str, scope: &str, message: &str) {
    let dir = data_dir.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{}.log", ymd(db::now_ms())));
    let line = format!("{} [{}] {} {}
", db::now_ms(), level, scope, message);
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
            append(state, "error", &pick(p, &["scope", "domain"]), &pick(p, &["message", "msg", "text"]))?;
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
