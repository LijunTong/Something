// 在线请求的公共层：HTTP 客户端、超时、错误归一化，以及凭据解包。
// 只做网络与解析，不写库；各域自己决定怎么落库。
use serde_json::Value;
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::db::ApiError;

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// 代理设置（对应 settings 里的 network 段）：
/// - `auto`：先读 Windows 系统代理（注册表 ProxyEnable / ProxyServer），再退回 HTTPS_PROXY 这类环境变量；
/// - `off`：直连，忽略系统代理；
/// - `custom`：用 proxy 里的地址（例如 http://127.0.0.1:7897）。
/// 由 domains/settings.rs 在启动与保存设置时下发，见 apply_network()。
static PROXY_MODE: RwLock<(String, String)> = RwLock::new((String::new(), String::new()));
/// 读注册表有开销，系统代理缓存 60 秒；设置变更时清空。
static SYS_PROXY: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);

/// 设置变更时调用：写入模式与地址，并让系统代理缓存失效。
pub fn set_proxy_config(mode: &str, url: &str) {
    if let Ok(mut g) = PROXY_MODE.write() {
        *g = (mode.trim().to_ascii_lowercase(), url.trim().to_string());
    }
    if let Ok(mut c) = SYS_PROXY.lock() {
        *c = None;
    }
}

fn proxy_config() -> (String, String) {
    PROXY_MODE
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| (String::new(), String::new()))
}

/// 解析当前生效的代理：第二个值是来源（custom / system / env / none），设置页要显示。
fn resolve_proxy() -> (Option<String>, &'static str) {
    let (mode, url) = proxy_config();
    match mode.as_str() {
        "off" => (None, "none"),
        "custom" => {
            if url.is_empty() {
                auto_proxy()
            } else {
                (Some(normalize_proxy(&url)), "custom")
            }
        }
        _ => auto_proxy(),
    }
}

fn auto_proxy() -> (Option<String>, &'static str) {
    if let Some(p) = system_proxy() {
        return (Some(p), "system");
    }
    match env_proxy() {
        Some(p) => (Some(p), "env"),
        None => (None, "none"),
    }
}

#[cfg(windows)]
fn system_proxy() -> Option<String> {
    if let Ok(c) = SYS_PROXY.lock() {
        if let Some((at, v)) = c.as_ref() {
            if at.elapsed() < Duration::from_secs(60) {
                return v.clone();
            }
        }
    }
    let v = read_system_proxy();
    if let Ok(mut c) = SYS_PROXY.lock() {
        *c = Some((Instant::now(), v.clone()));
    }
    v
}

#[cfg(not(windows))]
fn system_proxy() -> Option<String> {
    None
}

/// 读 Windows 系统代理：ProxyEnable=1 且 ProxyServer 非空才算开启（与浏览器同一份设置）。
#[cfg(windows)]
fn read_system_proxy() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
        .ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").ok()?;
    if enabled == 0 {
        return None;
    }
    let server: String = key.get_value("ProxyServer").ok()?;
    parse_proxy_server(&server)
}

/// ProxyServer 有两种写法：`127.0.0.1:7897` 或 `http=127.0.0.1:7897;https=127.0.0.1:7897`。
fn parse_proxy_server(server: &str) -> Option<String> {
    let server = server.trim();
    if server.is_empty() {
        return None;
    }
    if !server.contains('=') {
        return Some(normalize_proxy(server));
    }
    let mut fallback = None;
    let mut http_addr = None;
    for item in server.split(';') {
        let Some((scheme, addr)) = item.split_once('=') else {
            continue;
        };
        let addr = addr.trim();
        if addr.is_empty() {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(addr.to_string());
        }
        if scheme.trim().eq_ignore_ascii_case("http") {
            http_addr = Some(addr.to_string());
        }
    }
    let addr = http_addr.or(fallback)?;
    Some(normalize_proxy(&addr))
}

fn normalize_proxy(addr: &str) -> String {
    let addr = addr.trim().trim_end_matches('/');
    if addr.contains("://") {
        addr.to_string()
    } else {
        format!("http://{addr}")
    }
}

fn env_proxy() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(normalize_proxy(v));
            }
        }
    }
    None
}

/// 取 URL 里的主机名（不带端口，IPv6 保留方括号）。
fn host_of(url: &str) -> Option<String> {
    let rest = url.trim();
    let rest = match rest.split_once("://") {
        Some((_, r)) => r,
        None => rest,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = match authority.rsplit_once('@') {
        Some((_, a)) => a,
        None => authority,
    };
    let host = if authority.starts_with('[') {
        match authority.find(']') {
            Some(end) => &authority[..=end],
            None => authority,
        }
    } else {
        authority.split(':').next().unwrap_or("")
    };
    Some(host.to_ascii_lowercase())
}

/// 本机回环（本地 MCP 服务、探针、本机自建邮件服务）不能走代理，否则一律连不上。
fn is_bypass_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "localhost" || h == "[::1]" || h == "::1" || h == "0.0.0.0" || h.starts_with("127.")
}

fn is_bypass(url: &str) -> bool {
    host_of(url).map(|h| is_bypass_host(&h)).unwrap_or(false)
}

/// 裸 TCP 客户端用（邮件 IMAP/SMTP 走 HTTP CONNECT 隧道）：给主机名，返回该用的代理；None = 直连。
pub fn proxy_for_host(host: &str) -> Option<String> {
    if is_bypass_host(host) {
        return None;
    }
    resolve_proxy().0
}

/// 给任意 AgentBuilder 套上代理；本机回环直连。更新下载自己建 Agent，也要走这里。
pub fn apply_proxy(builder: ureq::AgentBuilder, url: &str) -> ureq::AgentBuilder {
    if is_bypass(url) {
        return builder;
    }
    match resolve_proxy() {
        (Some(addr), _) => match ureq::Proxy::new(&addr) {
            Ok(proxy) => builder.proxy(proxy),
            Err(e) => {
                eprintln!("[net] 代理地址无效 {}：{}", addr, e);
                builder
            }
        },
        (None, _) => builder,
    }
}

/// 设置页用：当前模式、配置地址、实际生效地址与来源。
pub fn proxy_info() -> Value {
    let (mode, url) = proxy_config();
    let (effective, source) = resolve_proxy();
    serde_json::json!({
        "mode": if mode.is_empty() { "auto".to_string() } else { mode },
        "proxy": url,
        "effective": effective.unwrap_or_default(),
        "source": source,
    })
}

fn agent(url: &str, timeout_ms: u64) -> ureq::Agent {
    apply_proxy(
        ureq::AgentBuilder::new().timeout(Duration::from_millis(timeout_ms)),
        url,
    )
    .build()
}

/// GET，返回状态码与文本；4xx/5xx 不抛错，交给调用方按业务处理。
pub fn get(url: &str, headers: &[(&str, &str)], timeout_ms: u64) -> Result<HttpResponse, ApiError> {
    do_get(agent(url, timeout_ms), url, headers)
}

/// 强制直连的一版（不走代理）：GitHub 接口按出口 IP 限流，代理出口被限时用它重试一次。
pub fn get_direct(url: &str, headers: &[(&str, &str)], timeout_ms: u64) -> Result<HttpResponse, ApiError> {
    let ag = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(timeout_ms))
        .build();
    do_get(ag, url, headers)
}

fn do_get(ag: ureq::Agent, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, ApiError> {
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

/// 这个地址当前是否真的会走代理（回环与本机直连返回 false）。
pub fn proxy_in_use(url: &str) -> bool {
    !is_bypass(url) && resolve_proxy().0.is_some()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_proxy_server() {
        assert_eq!(parse_proxy_server("127.0.0.1:7897").as_deref(), Some("http://127.0.0.1:7897"));
    }

    #[test]
    fn parses_scheme_mapped_proxy_server() {
        assert_eq!(
            parse_proxy_server("http=127.0.0.1:7897;https=127.0.0.1:7898").as_deref(),
            Some("http://127.0.0.1:7897")
        );
    }

    #[test]
    fn keeps_existing_scheme_and_strips_slash() {
        assert_eq!(parse_proxy_server("http://10.0.0.2:8080/").as_deref(), Some("http://10.0.0.2:8080"));
        assert_eq!(parse_proxy_server("  ").as_deref(), None);
    }

    #[test]
    fn loopback_bypasses_proxy() {
        assert!(is_bypass("http://127.0.0.1:9000/mcp"));
        assert!(is_bypass("http://localhost:5173/"));
        assert!(is_bypass("http://[::1]:8080/x"));
        assert!(!is_bypass("https://github.com/a"));
        assert_eq!(host_of("https://api.github.com/repos/x").as_deref(), Some("api.github.com"));
        assert_eq!(host_of("http://[::1]:8080/x").as_deref(), Some("[::1]"));
    }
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
