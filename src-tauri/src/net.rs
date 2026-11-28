// 在线请求的公共层：HTTP 客户端、超时、错误归一化，以及凭据解包。
// 只做网络与解析，不写库；各域自己决定怎么落库。
use serde_json::Value;
use std::time::Duration;

use crate::db::ApiError;

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

fn agent(timeout_ms: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(timeout_ms))
        .build()
}

/// GET，返回状态码与文本；4xx/5xx 不抛错，交给调用方按业务处理。
pub fn get(url: &str, headers: &[(&str, &str)], timeout_ms: u64) -> Result<HttpResponse, ApiError> {
    let ag = agent(timeout_ms);
    let mut req = ag.get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    match req.call() {
        Ok(resp) => Ok(read(resp)),
        Err(ureq::Error::Status(_, resp)) => Ok(read(resp)),
        Err(e) => Err(network_error(&e.to_string())),
    }
}

fn read(resp: ureq::Response) -> HttpResponse {
    let status = resp.status();
    let etag = resp.header("etag").map(|s| s.to_string());
    let last_modified = resp.header("last-modified").map(|s| s.to_string());
    let body = resp.into_string().unwrap_or_default();
    HttpResponse { status, body, etag, last_modified }
}

pub fn network_error(detail: &str) -> ApiError {
    ApiError::new("NETWORK", &format!("网络请求失败：{}", detail))
}

/// GET 并解析 JSON；非 2xx 或非 JSON 给出可读错误。
pub fn get_json(url: &str, headers: &[(&str, &str)], timeout_ms: u64) -> Result<Value, ApiError> {
    let resp = get(url, headers, timeout_ms)?;
    if !(200..300).contains(&resp.status) {
        return Err(ApiError::new(
            &format!("HTTP_{}", resp.status),
            &format!("请求被拒绝（HTTP {}）", resp.status),
        ));
    }
    serde_json::from_str::<Value>(&resp.body)
        .map_err(|_| ApiError::new("BAD_JSON", "服务端返回的不是 JSON"))
}

/// 读 app_setting 里的原始值（不存在返回 None）。
pub fn setting_raw(conn: &rusqlite::Connection, key: &str) -> Option<String> {
    let row = crate::db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[serde_json::json!(key)])
        .ok()??;
    row.get("value").and_then(|v| v.as_str()).map(|s| s.to_string())
}

/// 读 app_setting 里的 JSON 对象（不存在或不是对象时返回空对象）。
pub fn setting_json(conn: &rusqlite::Connection, key: &str) -> Value {
    setting_raw(conn, key)
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// 凭据解包：新版是 `{"plain":"..."}`，旧版可能直接是明文或 JSON 字符串。
pub fn unpack_secret(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(s) {
            if let Some(Value::String(plain)) = map.get("plain") {
                return plain.clone();
            }
        }
    }
    if s.starts_with('"') {
        if let Ok(Value::String(inner)) = serde_json::from_str::<Value>(s) {
            return inner;
        }
    }
    s.to_string()
}

/// 读明文凭据设置（例如 weatherKey / parcelKey_xxx）。
pub fn setting_secret(conn: &rusqlite::Connection, key: &str) -> String {
    setting_raw(conn, key).map(|raw| unpack_secret(&raw)).unwrap_or_default()
}

/// URL 查询串拼接（值做百分号编码，避免中文与空格出问题）。
pub fn encode_query(pairs: &[(&str, String)]) -> String {
    let mut out = String::new();
    for (k, v) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(k);
        out.push('=');
        out.push_str(&percent_encode(v));
    }
    out
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for b in input.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
