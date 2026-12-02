//! 邮件网络层：IMAP 收信、SMTP 发信、账户连通性测试（对齐 electron/services/mailNet.cjs）。
//!
//! 只用 native-tls + 标准库手写最小 IMAP4rev1 / SMTP 客户端，不引入第三方协议库：
//! - 端口 993（IMAP）/ 465（SMTP）走隐式 TLS；143 / 其他端口先明文再 STARTTLS；
//! - 网络阶段一律在事务外，落库阶段一次性 with_tx 提交（与 Electron 版一致）；
//! - 失败返回结构化错误码：NETWORK / TLS_FAILED / IMAP_AUTH_FAILED / SMTP_AUTH_FAILED 等。
//!
//! SQL 只出现在本文件与 domains/mail.rs 两处；本文件只负责协议、报文解析与同步/发信落库。
use crate::db::{self, ApiError};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use native_tls::{TlsConnector, TlsStream};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::time::Duration;

const TIMEOUT_MS: u64 = 15_000;
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// 服务器上更早的未读邮件也要补拉，否则界面未读数会一直偏小（mailNet.cjs 的 unseenLimit 默认 100）。
const UNSEEN_LIMIT: usize = 100;

const DEFAULT_FOLDERS: [(&str, &str); 4] =
    [("收件箱", "inbox"), ("已发送", "sent"), ("草稿箱", "draft"), ("垃圾箱", "trash")];

// —— 通用小工具 ——

/// 服务端错误原文可能很长（QQ/163 会附整段帮助链接），截断后再回给界面展示。
fn err_text(text: &str) -> String {
    let t = text.trim();
    let t = if t.is_empty() { "UNKNOWN" } else { t };
    if t.chars().count() > 200 {
        let mut s: String = t.chars().take(200).collect();
        s.push('…');
        s
    } else {
        t.to_string()
    }
}

/// 认证失败几乎都是配置问题，附上可执行提示，避免用户只看到服务器英文原文。
fn auth_text(text: &str) -> String {
    let raw = err_text(text);
    let low = raw.to_ascii_lowercase();
    let hit = low.contains("authenticationfailed")
        || low.contains("login fail")
        || low.contains("login failed")
        || low.contains("authentication failed")
        || low.contains("invalid credentials")
        || low.contains("535")
        || low.contains("534")
        || low.contains("530");
    if hit {
        format!(
            "{} ｜ 提示：QQ/163 等邮箱必须用网页端生成的「授权码」当密码，并先开启 IMAP/SMTP 服务；用户名填完整邮箱；连续失败会被临时限流，等 10 分钟再试。",
            raw
        )
    } else {
        raw
    }
}

/// 大小写不敏感查找：返回原串里的字节下标（hay 只做 ASCII 小写，字节长度不变）。
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    hay.to_ascii_lowercase().find(&needle.to_ascii_lowercase())
}

fn contains_ci(hay: &str, needle: &str) -> bool {
    find_ci(hay, needle).is_some()
}

/// 大小写不敏感替换（needle 必须是 ASCII，保证字节长度一致）。
fn replace_ci(hay: &str, needle: &str, to: &str) -> String {
    let mut out = String::with_capacity(hay.len());
    let mut rest = hay;
    loop {
        match find_ci(rest, needle) {
            Some(i) => {
                out.push_str(&rest[..i]);
                out.push_str(to);
                rest = &rest[i + needle.len()..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

/// IMAP 字符串字面量：反斜杠与双引号要转义。
fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// SMTP 的 2xx 判定，等价 /^2[0-9][0-9][ ]/。
fn is_2xx(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() >= 4 && b[0] == b'2' && b[1].is_ascii_digit() && b[2].is_ascii_digit() && b[3] == b' '
}

/// 凭据解包：新版是 `{"plain":"..."}`；旧版可能是 JSON 字符串或裸明文（对齐 electron/services/secret.cjs）。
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

/// 明文落库格式；外层 JSON 便于与旧密文区分（mail.cjs 的 encryptSecret）。
pub fn pack_secret(plain: &str) -> String {
    json!({ "plain": plain }).to_string()
}

// —— 连接与读取 ——

enum Stream {
    Plain(TcpStream),
    Tls(TlsStream<TcpStream>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

impl Stream {
    fn shutdown(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.shutdown(Shutdown::Both),
            Stream::Tls(s) => s.shutdown(),
        }
    }
}

/// 给连接套读写超时与 nodelay（TLS 握手也吃这份超时）。
fn tune(stream: TcpStream) -> TcpStream {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(TIMEOUT_MS)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(TIMEOUT_MS)));
    let _ = stream.set_nodelay(true);
    stream
}

/// 直连：逐个候选地址试，超时 15 s。
fn tcp_connect_direct(host: &str, port: u16) -> Result<TcpStream, ApiError> {
    let addrs = (host, port).to_socket_addrs().map_err(|e| {
        ApiError::new("NETWORK", &format!("解析服务器地址失败：{}", err_text(&e.to_string())))
    })?;
    let mut last = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(TIMEOUT_MS)) {
            Ok(s) => return Ok(tune(s)),
            Err(e) => last = e.to_string(),
        }
    }
    Err(ApiError::new(
        "NETWORK",
        &format!("连接 {}:{} 失败：{}", host, port, err_text(&last)),
    ))
}

/// 拆代理地址：支持 `http://user:pass@127.0.0.1:7897`，也允许省略 scheme 与尾部斜杠。
/// 返回 (Proxy-Authorization 的 base64, 代理主机, 代理端口)。
fn proxy_endpoint(proxy: &str) -> Result<(Option<String>, String, u16), ApiError> {
    let raw = proxy.trim();
    let rest = match raw.split_once("://") {
        Some((_, r)) => r,
        None => raw,
    };
    let rest = rest.trim_end_matches('/');
    let (auth, hostport) = match rest.rsplit_once('@') {
        Some((userinfo, hp)) => (Some(STANDARD.encode(userinfo)), hp),
        None => (None, rest),
    };
    let Some((host, port_text)) = hostport.rsplit_once(':') else {
        return Err(ApiError::new("NETWORK", &format!("代理地址缺少端口：{}", proxy)));
    };
    if host.is_empty() || port_text.is_empty() {
        return Err(ApiError::new("NETWORK", &format!("代理地址不完整：{}", proxy)));
    }
    let port = port_text
        .parse::<u16>()
        .map_err(|_| ApiError::new("NETWORK", &format!("代理端口无效：{}", port_text)))?;
    Ok((auth, host.to_string(), port))
}

/// 读代理响应头直到空行；代理头很短，上限 8 KB，避免异常响应把内存吃光。
fn read_proxy_head(stream: &mut TcpStream) -> Result<String, ApiError> {
    const MAX_HEAD: usize = 8 * 1024;
    let mut buf: Vec<u8> = Vec::with_capacity(256);
    let mut chunk = [0u8; 256];
    loop {
        let n = stream.read(&mut chunk).map_err(|e| {
            ApiError::new("NETWORK", &format!("等待代理响应失败：{}", err_text(&e.to_string())))
        })?;
        if n == 0 {
            return Err(ApiError::new("NETWORK", "代理在建立隧道前关闭了连接"));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            return Ok(String::from_utf8_lossy(&buf).to_string());
        }
        if buf.len() > MAX_HEAD {
            return Err(ApiError::new("NETWORK", "代理响应头过长，已放弃"));
        }
    }
}

/// 经 HTTP 代理建隧道：发 CONNECT，等 `200` 后把这条 socket 当直连返回，TLS 照旧握在隧道上。
/// IMAP/SMTP 不是 HTTP，代理只能帮我们开一条 TCP 隧道，不能像 ureq 那样直接传 URL。
fn tcp_connect_via_proxy(proxy: &str, host: &str, port: u16) -> Result<TcpStream, ApiError> {
    let (auth, proxy_host, proxy_port) = proxy_endpoint(proxy)?;
    let mut stream = tcp_connect_direct(&proxy_host, proxy_port)?;
    let mut req = format!(
        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\nProxy-Connection: keep-alive\r\n"
    );
    if let Some(token) = auth {
        req.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| {
        ApiError::new("NETWORK", &format!("向代理发送 CONNECT 失败：{}", err_text(&e.to_string())))
    })?;
    stream.flush().ok();
    let head = read_proxy_head(&mut stream)?;
    let status = head.lines().next().unwrap_or("").trim().to_string();
    let code = status
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    if code != 200 {
        return Err(ApiError::new(
            "NETWORK",
            &format!("代理拒绝建立隧道（{}）：{}", proxy, status),
        ));
    }
    Ok(stream)
}

/// 建 TCP 连接：配置了代理就走 HTTP CONNECT 隧道，代理失败回退直连——
/// 代理挂了不该连邮件一起挂（这也是「先试代理、失败重试直连」的落点）。
fn tcp_connect(host: &str, port: u16) -> Result<TcpStream, ApiError> {
    let Some(proxy) = crate::net::proxy_for_host(host) else {
        return tcp_connect_direct(host, port);
    };
    match tcp_connect_via_proxy(&proxy, host, port) {
        Ok(stream) => Ok(stream),
        Err(e) => {
            eprintln!(
                "[mail] 经代理 {} 连 {}:{} 失败（{}），回退直连",
                proxy, host, port, e.message
            );
            tcp_connect_direct(host, port)
        }
    }
}

/// 把已建立的连接升级成 TLS（隐式 TLS 与 STARTTLS 共用）。
fn tls_wrap(host: &str, plain: TcpStream) -> Result<Stream, ApiError> {
    let connector = TlsConnector::builder()
        .build()
        .map_err(|e| ApiError::new("TLS_FAILED", &format!("初始化 TLS 失败：{}", err_text(&e.to_string()))))?;
    let tls = connector
        .connect(host, plain)
        .map_err(|e| ApiError::new("TLS_FAILED", &format!("TLS 握手失败：{}", err_text(&e.to_string()))))?;
    Ok(Stream::Tls(tls))
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    if buf.len() < 2 {
        return None;
    }
    buf.windows(2).position(|w| w == b"\r\n")
}

/// 行尾的 IMAP 字面量长度：`... {1234}` → Some(1234)。
fn literal_size(line: &str) -> Option<usize> {
    let t = line.trim_end();
    if !t.ends_with('}') {
        return None;
    }
    let open = t.rfind('{')?;
    let inner = &t[open + 1..t.len() - 1];
    if inner.is_empty() || !inner.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    inner.parse::<usize>().ok()
}

/// 带行缓冲的连接：识别 IMAP 的 {N} 字面量，字面量按字节取满再接下一行。
struct Conn {
    stream: Option<Stream>,
    buf: Vec<u8>,
    host: String,
}

impl Conn {
    fn open(host: &str, port: u16, implicit_tls: bool) -> Result<Conn, ApiError> {
        let plain = tcp_connect(host, port)?;
        let stream = if implicit_tls { tls_wrap(host, plain)? } else { Stream::Plain(plain) };
        Ok(Conn { stream: Some(stream), buf: Vec::new(), host: host.to_string() })
    }

    /// STARTTLS：把明文连接交给 TLS 接管，缓冲里已读到的字节保留。
    fn upgrade(&mut self) -> Result<(), ApiError> {
        let plain = match self.stream.take() {
            Some(Stream::Plain(s)) => s,
            other => {
                self.stream = other;
                return Err(ApiError::new("TLS_FAILED", "连接已是加密状态，无法再次 STARTTLS"));
            }
        };
        let host = self.host.clone();
        match tls_wrap(&host, plain) {
            Ok(s) => {
                self.stream = Some(s);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn write_str(&mut self, text: &str) -> Result<(), ApiError> {
        let Some(s) = self.stream.as_mut() else {
            return Err(ApiError::new("NETWORK", "连接已关闭"));
        };
        s.write_all(text.as_bytes())
            .and_then(|_| s.flush())
            .map_err(|e| ApiError::new("NETWORK", &format!("发送数据失败：{}", err_text(&e.to_string()))))
    }

    fn fill(&mut self) -> Result<(), ApiError> {
        let mut chunk = [0u8; 8192];
        let Some(s) = self.stream.as_mut() else {
            return Err(ApiError::new("NETWORK", "连接已关闭"));
        };
        match s.read(&mut chunk) {
            Ok(0) => Err(ApiError::new("NETWORK", "连接被服务器关闭")),
            Ok(n) => {
                self.buf.extend_from_slice(&chunk[..n]);
                Ok(())
            }
            Err(e) => Err(ApiError::new("NETWORK", &format!("读取数据失败：{}", err_text(&e.to_string())))),
        }
    }

    fn read_line(&mut self) -> Result<(String, Option<Vec<u8>>), ApiError> {
        loop {
            if let Some(idx) = find_crlf(&self.buf) {
                let line = String::from_utf8_lossy(&self.buf[..idx]).to_string();
                self.buf.drain(..idx + 2);
                match literal_size(&line) {
                    Some(need) => {
                        while self.buf.len() < need {
                            self.fill()?;
                        }
                        let literal = self.buf[..need].to_vec();
                        self.buf.drain(..need);
                        return Ok((line, Some(literal)));
                    }
                    None => return Ok((line, None)),
                }
            }
            self.fill()?;
        }
    }

    fn read_until(
        &mut self,
        mut check: impl FnMut(&str) -> bool,
    ) -> Result<Vec<(String, Option<Vec<u8>>)>, ApiError> {
        let mut out: Vec<(String, Option<Vec<u8>>)> = Vec::new();
        loop {
            let item = self.read_line()?;
            let done = check(&item.0);
            out.push(item);
            if done {
                return Ok(out);
            }
        }
    }

    fn close(&mut self) {
        if let Some(s) = self.stream.as_mut() {
            let _ = s.flush();
            let _ = s.shutdown();
        }
        self.stream = None;
    }
}
// —— 报文解码 ——

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|b| *b as char).collect()
}

fn latin1_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let cp = ch as u32;
        if cp <= 0xff {
            out.push(cp as u8);
        } else {
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        }
    }
    out
}

/// 字符集解码。Rust 侧没有 ICU：GBK/Big5 等非 UTF-8 编码按 UTF-8 兜底（见交付说明）。
fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let cs = charset.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
    match cs.as_str() {
        "" | "utf-8" | "utf8" | "us-ascii" | "ascii" => String::from_utf8_lossy(bytes).to_string(),
        "iso-8859-1" | "latin1" | "windows-1252" => latin1(bytes),
        _ => String::from_utf8_lossy(bytes).to_string(),
    }
}

/// 头字段解析：续行（行首空格/制表符）拼接到上一个字段。
fn parse_headers(text: &str) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    let mut last = String::new();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if (line.starts_with(' ') || line.starts_with('\t')) && !last.is_empty() {
            if let Some(v) = map.get_mut(&last) {
                v.push(' ');
                v.push_str(line.trim());
            }
            continue;
        }
        if let Some(idx) = line.find(':') {
            let key = line[..idx].trim().to_ascii_lowercase();
            let val = line[idx + 1..].trim().to_string();
            last = key.clone();
            map.insert(key, val);
        }
    }
    map
}

/// `Name <addr>` 或裸地址；名称先解 MIME 编码。
fn parse_address(value: &str) -> (String, String) {
    let raw = decode_mime_words(&value.replace(['\r', '\n'], " ").trim().to_string());
    if let (Some(lt), Some(gt)) = (raw.find('<'), raw.rfind('>')) {
        if lt < gt {
            let name = raw[..lt].trim().trim_matches('"').trim().to_string();
            let addr = raw[lt + 1..gt].trim().to_string();
            return (name, addr);
        }
    }
    (String::new(), raw.replace(['<', '>'], "").trim().to_string())
}

fn parse_address_list(value: &str) -> Vec<String> {
    if value.trim().is_empty() {
        return Vec::new();
    }
    value
        .split(',')
        .map(|part| parse_address(part).1)
        .filter(|a| !a.is_empty())
        .collect()
}

/// 解 `=?charset?B|Q?text?=` 形式的 MIME 编码字；不是编码字的部分原样保留。
fn decode_mime_words(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let Some(start) = rest.find("=?") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let tail = &rest[start + 2..];
        let parsed = (|| -> Option<(String, char, String, usize)> {
            let q1 = tail.find('?')?;
            let charset = tail[..q1].to_string();
            let after1 = &tail[q1 + 1..];
            let q2 = after1.find('?')?;
            let enc = after1[..q2].chars().next()?;
            let after2 = &after1[q2 + 1..];
            let q3 = after2.find("?=")?;
            let text = after2[..q3].to_string();
            let next = start + 2 + q1 + 1 + q2 + 1 + q3 + 2;
            Some((charset, enc, text, next))
        })();
        match parsed {
            Some((charset, enc, text, next)) if next <= rest.len() => {
                let decoded = if enc.eq_ignore_ascii_case(&'B') {
                    match STANDARD.decode(text.trim().as_bytes()) {
                        Ok(bytes) => decode_charset(&bytes, &charset),
                        Err(_) => text.clone(),
                    }
                } else {
                    let unescaped = text.replace('_', " ");
                    decode_charset(&qp_decode(unescaped.as_bytes()), &charset)
                };
                out.push_str(&decoded);
                rest = &rest[next..];
            }
            _ => {
                out.push_str("=?");
                rest = &rest[start + 2..];
            }
        }
    }
    out
}

fn qp_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        if b == b'=' {
            if input.get(i + 1) == Some(&b'\r') && input.get(i + 2) == Some(&b'\n') {
                i += 3;
                continue;
            }
            if input.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            let hex = input.get(i + 1..i + 3);
            if let Some(h) = hex {
                if h.len() == 2 && h[0].is_ascii_hexdigit() && h[1].is_ascii_hexdigit() {
                    let hi = (h[0] as char).to_digit(16).unwrap_or(0) as u8;
                    let lo = (h[1] as char).to_digit(16).unwrap_or(0) as u8;
                    out.push(hi * 16 + lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// 正文传输编码解码（base64 / quoted-printable / 7bit-8bit）。
fn decode_transfer(body: &str, cte: &str, charset: &str) -> String {
    let enc = cte.trim().to_ascii_lowercase();
    if enc == "base64" {
        let clean: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        match STANDARD.decode(clean.as_bytes()) {
            Ok(bytes) => decode_charset(&bytes, charset),
            Err(_) => String::new(),
        }
    } else if enc == "quoted-printable" {
        decode_charset(&qp_decode(body.as_bytes()), charset)
    } else {
        decode_charset(&latin1_bytes(body), charset)
    }
}

/// 去掉 script/style 整段（内容不能当正文）。
fn remove_script_style(html: &str) -> String {
    let mut s = html.to_string();
    loop {
        let low = s.to_ascii_lowercase();
        let start = match (low.find("<script"), low.find("<style")) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(start) = start else { break };
        let tag = if low[start..].starts_with("<script") { "script" } else { "style" };
        let marker = format!("</{}>", tag);
        if let Some(end) = low[start..].find(&marker) {
            s.replace_range(start..start + end + marker.len(), "");
        } else {
            s.truncate(start);
            break;
        }
    }
    s
}

/// HTML → 纯文本兜底（列表 snippet 与无 HTML 时的正文）。
fn strip_tags(html: &str) -> String {
    let cleaned = remove_script_style(html);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut out = String::with_capacity(cleaned.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '<' {
            let mut j = i + 1;
            let mut closing = false;
            if j < chars.len() && chars[j] == '/' {
                closing = true;
                j += 1;
            }
            let mut name = String::new();
            while j < chars.len() && (chars[j].is_ascii_alphanumeric()) {
                name.push(chars[j].to_ascii_lowercase());
                j += 1;
            }
            while j < chars.len() && chars[j] != '>' {
                j += 1;
            }
            if name == "br" || (closing && matches!(name.as_str(), "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")) {
                out.push('\n');
            }
            i = if j < chars.len() { j + 1 } else { j };
            continue;
        }
        out.push(c);
        i += 1;
    }
    let mut text = out;
    text = replace_ci(&text, "&nbsp;", " ");
    text = replace_ci(&text, "&lt;", "<");
    text = replace_ci(&text, "&gt;", ">");
    text = replace_ci(&text, "&quot;", "\"");
    text = decode_numeric_entities(&text);
    text = replace_ci(&text, "&amp;", "&");
    collapse_newlines(&text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// `&#123;` 数字实体。
fn decode_numeric_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let Some(start) = rest.find("&#") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let tail = &rest[start + 2..];
        let Some(semi) = tail.find(';') else {
            out.push_str(&rest[start..start + 2]);
            rest = tail;
            continue;
        };
        let digits = &tail[..semi];
        match digits.parse::<u32>().ok().and_then(char::from_u32) {
            Some(ch) => {
                out.push(ch);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push_str(&rest[start..start + 2 + semi + 1]);
                rest = &tail[semi + 1..];
            }
        }
    }
    out
}

fn collapse_newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut nl = 0;
    for ch in text.chars() {
        if ch == '\n' {
            nl += 1;
            if nl <= 2 {
                out.push('\n');
            }
        } else {
            nl = 0;
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// 取 Content-Type 里的参数值（boundary / charset）；值可能带引号。
fn header_param(header: &str, name: &str) -> Option<String> {
    for seg in header.split(';').skip(1) {
        if let Some((k, v)) = seg.split_once('=') {
            if k.trim().eq_ignore_ascii_case(name) {
                let v = v.trim().trim_matches('"');
                let v = v.split(';').next().unwrap_or(v).trim();
                if v.is_empty() {
                    return None;
                }
                return Some(v.to_string());
            }
        }
    }
    None
}

struct Part {
    text: String,
    html: String,
}

/// 正文解析：multipart 里同时保留 text/plain 与 text/html 原文（depth 最多 6 层）。
fn parse_part(raw: &str, depth: usize) -> Option<Part> {
    let (head, body) = match raw.find("\r\n\r\n") {
        Some(i) => (&raw[..i], &raw[i + 4..]),
        None => (raw, ""),
    };
    let headers = parse_headers(head);
    let ctype = headers
        .get("content-type")
        .cloned()
        .unwrap_or_else(|| "text/plain; charset=utf-8".to_string());
    let cte = headers.get("content-transfer-encoding").cloned().unwrap_or_default();
    if ctype.trim().to_ascii_lowercase().starts_with("multipart/") && depth < 6 {
        let Some(boundary) = header_param(&ctype, "boundary") else {
            return None;
        };
        let sep = format!("--{}", boundary);
        let mut text = String::new();
        let mut html_text = String::new();
        for chunk in body.split(&sep) {
            let trimmed = chunk.trim();
            if trimmed.is_empty() || trimmed == "--" {
                continue;
            }
            let chunk = chunk
                .strip_prefix("\r\n")
                .or_else(|| chunk.strip_prefix('\n'))
                .unwrap_or(chunk);
            if let Some(part) = parse_part(chunk, depth + 1) {
                // 同一封信可能有多个分支（alternative 的纯文本与 HTML、内嵌 multipart），
                // 每个字段各取第一个非空值；嵌套 multipart 的 kind 是 Mixed，必须一并收下，
                // 否则 multipart/mixed → multipart/alternative 这种常见结构会被整封丢掉。
                if text.trim().is_empty() && !part.text.trim().is_empty() {
                    text = part.text;
                }
                if html_text.trim().is_empty() && !part.html.trim().is_empty() {
                    html_text = part.html;
                }
            }
        }
        if text.trim().is_empty() && html_text.trim().is_empty() {
            return None;
        }
        return Some(Part { text, html: html_text });
    }
    let charset = header_param(&ctype, "charset").unwrap_or_else(|| "utf-8".to_string());
    let text = decode_transfer(body, &cte, &charset);
    let ct = ctype.trim().to_ascii_lowercase();
    if ct.starts_with("text/html") {
        return Some(Part { text: strip_tags(&text), html: text });
    }
    if ct.starts_with("text/plain") {
        return Some(Part { text, html: String::new() });
    }
    Some(Part { text: String::new(), html: String::new() })
}
// —— IMAP 客户端 ——

struct Fetched {
    uid: String,
    flags: String,
    header: String,
    body: Vec<u8>,
}

struct Reply {
    lines: Vec<(String, Option<Vec<u8>>)>,
}

struct Imap {
    conn: Conn,
    tag: usize,
}

/// 状态行必须是 `A{n} OK ...`（大小写不敏感）。
fn reply_ok(reply: &Reply, tag: usize) -> bool {
    let prefix = format!("A{} ", tag);
    let Some((status, _)) = reply.lines.last() else {
        return false;
    };
    if let Some(rest) = status.strip_prefix(&prefix) {
        return rest
            .split_whitespace()
            .next()
            .map(|t| t.eq_ignore_ascii_case("OK"))
            .unwrap_or(false);
    }
    false
}

/// 失败时优先回带 NO/BAD 的那几行，服务端的说明比状态行有用。
fn reply_detail(reply: &Reply) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (line, _) in &reply.lines {
        if contains_ci(line, " NO ") || contains_ci(line, " BAD ") || line.trim_start().to_ascii_uppercase().starts_with("* NO") || line.trim_start().to_ascii_uppercase().starts_with("* BAD") {
            parts.push(line.trim().to_string());
        }
    }
    if parts.is_empty() {
        reply.lines.last().map(|(l, _)| l.trim().to_string()).unwrap_or_default()
    } else {
        parts.join(" | ")
    }
}

fn parse_exists(reply: &Reply) -> usize {
    for (line, _) in &reply.lines {
        let low = line.to_ascii_lowercase();
        if low.starts_with("* ") && low.contains(" exists") {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.len() >= 2 {
                if let Ok(n) = tokens[1].parse::<usize>() {
                    return n;
                }
            }
        }
    }
    0
}

fn parse_search(reply: &Reply) -> Vec<String> {
    let mut out = Vec::new();
    for (line, _) in &reply.lines {
        if contains_ci(line, "* SEARCH") {
            let low = line.to_ascii_lowercase();
            let idx = low.find("search").map(|i| i + 6).unwrap_or(line.len());
            for token in line[idx..].split_whitespace() {
                if token.bytes().all(|b| b.is_ascii_digit()) {
                    out.push(token.to_string());
                }
            }
        }
    }
    out
}

/// 从一行里取 `KEY` 后面的数字（例如 `* 1 FETCH (UID 42 FLAGS ...)`）。
fn number_after(line: &str, key: &str) -> Option<i64> {
    let mut tokens = line.split_whitespace();
    while let Some(tok) = tokens.next() {
        let clean = tok.trim_matches(|c: char| c == '(' || c == ')' || c == '[' || c == ']');
        if clean.eq_ignore_ascii_case(key) {
            if let Some(next) = tokens.next() {
                let digits: String = next.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(v) = digits.parse::<i64>() {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn flags_of(line: &str) -> String {
    let low = line.to_ascii_lowercase();
    if let Some(i) = low.find("flags (") {
        let rest = &line[i + 7..];
        if let Some(end) = rest.find(')') {
            return rest[..end].to_string();
        }
    }
    String::new()
}

fn parse_fetch(reply: &Reply) -> Option<Fetched> {
    let mut uid = String::new();
    let mut flags = String::new();
    let mut header = Vec::new();
    let mut body = Vec::new();
    let mut has_header = false;
    let mut has_body = false;
    for (line, literal) in &reply.lines {
        if uid.is_empty() {
            if let Some(n) = number_after(line, "UID") {
                uid = n.to_string();
            }
        }
        if flags.is_empty() {
            flags = flags_of(line);
        }
        if let Some(bytes) = literal {
            let low = line.to_ascii_lowercase();
            if low.contains("body[header") {
                header = bytes.clone();
                has_header = true;
            } else if low.contains("body[text") || low.contains("body[1") {
                if body.len() < MAX_BODY_BYTES {
                    body = bytes[..bytes.len().min(MAX_BODY_BYTES)].to_vec();
                }
                has_body = true;
            }
        }
    }
    if uid.is_empty() || (!has_header && !has_body) {
        return None;
    }
    Some(Fetched { uid, flags, header: String::from_utf8_lossy(&header).to_string(), body })
}

impl Imap {
    /// 登录并返回可用会话：993 走隐式 TLS，143 走 STARTTLS。
    fn open(host: &str, port: u16, user: &str, pass: &str) -> Result<Imap, ApiError> {
        let implicit = port != 143;
        let mut conn = Conn::open(host, port, implicit)?;
        let (greeting, _) = conn.read_line()?;
        if !(contains_ci(&greeting, "* OK") || contains_ci(&greeting, "* PREAUTH")) {
            conn.close();
            return Err(ApiError::new(
                "IMAP_FAILED",
                &format!("IMAP 服务器未就绪：{}", err_text(&greeting)),
            ));
        }
        let mut imap = Imap { conn, tag: 0 };
        if !implicit {
            imap.cmd("STARTTLS", "IMAP_TLS_FAILED", false)?;
            imap.conn.upgrade()?;
        }
        imap.cmd(
            &format!("LOGIN {} {}", quote(user), quote(pass)),
            "IMAP_AUTH_FAILED",
            true,
        )?;
        // 网易系服务器对第三方客户端要求客户端标识，失败不影响后续命令
        let low_host = host.to_ascii_lowercase();
        if ["163.com", "126.com", "yeah.net", "188.com"].iter().any(|d| low_host.contains(d)) {
            let _ = imap.cmd(
                "ID (\"name\" \"Something\" \"version\" \"1.0\" \"vendor\" \"local\")",
                "IMAP_ID_FAILED",
                false,
            );
        }
        Ok(imap)
    }

    fn send(&mut self, text: &str) -> Result<usize, ApiError> {
        self.tag += 1;
        let tag = self.tag;
        self.conn.write_str(&format!("A{} {}\r\n", tag, text))?;
        Ok(tag)
    }

    fn cmd(&mut self, text: &str, code: &str, is_auth: bool) -> Result<Reply, ApiError> {
        let tag = self.send(text)?;
        let prefix = format!("A{} ", tag);
        let lines = self.conn.read_until(|line| line.starts_with(&prefix))?;
        let reply = Reply { lines };
        if reply_ok(&reply, tag) {
            return Ok(reply);
        }
        let detail = reply_detail(&reply);
        let shown = if is_auth { auth_text(&detail) } else { err_text(&detail) };
        Err(ApiError::new(code, &format!("IMAP 命令失败：{}", shown)))
    }

    /// 拉取 INBOX 最近的 limit 封，再补拉最新的未读（服务器未读数会参考这部分）。
    fn fetch_inbox(&mut self, limit: usize, unseen_limit: usize) -> Result<Vec<Message>, ApiError> {
        let select_reply = self.cmd("SELECT INBOX", "IMAP_SELECT_FAILED", false)?;
        let exists = parse_exists(&select_reply);
        let mut messages: Vec<Message> = Vec::new();
        let mut known: HashMap<String, bool> = HashMap::new();
        if exists > 0 {
            let limit = limit.max(1);
            let first = if exists > limit { exists - limit + 1 } else { 1 };
            for seq in first..=exists {
                let text = format!("FETCH {} (UID FLAGS BODY.PEEK[HEADER] BODY.PEEK[TEXT])", seq);
                let reply = self.cmd(&text, "IMAP_FETCH_FAILED", false)?;
                if let Some(f) = parse_fetch(&reply) {
                    known.insert(f.uid.clone(), true);
                    if let Some(m) = to_message(&f) {
                        messages.push(m);
                    }
                }
            }
        }
        if unseen_limit > 0 {
            if let Ok(reply) = self.cmd("UID SEARCH UNSEEN", "IMAP_SEARCH_FAILED", false) {
                let uids = parse_search(&reply);
                let start = uids.len().saturating_sub(unseen_limit);
                for uid in &uids[start..] {
                    if known.contains_key(uid) {
                        continue;
                    }
                    let text = format!("UID FETCH {} (UID FLAGS BODY.PEEK[HEADER] BODY.PEEK[TEXT])", uid);
                    match self.cmd(&text, "IMAP_FETCH_FAILED", false) {
                        Ok(reply) => {
                            if let Some(f) = parse_fetch(&reply) {
                                known.insert(f.uid.clone(), true);
                                if let Some(m) = to_message(&f) {
                                    messages.push(m);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }
        Ok(messages)
    }

    fn close(&mut self) {
        let _ = self.cmd("LOGOUT", "IMAP_LOGOUT_FAILED", false);
        self.conn.close();
    }
}

#[derive(Clone)]
struct Message {
    uid: String,
    msg_id: String,
    from_name: String,
    from_addr: String,
    to_addrs: Vec<String>,
    cc_addrs: Vec<String>,
    subject: String,
    body_html: String,
    body_text: String,
    has_attach: bool,
    sent_at: i64,
    read: bool,
    starred: bool,
}

fn header_of(headers: &HashMap<String, String>, key: &str) -> String {
    headers.get(key).cloned().unwrap_or_default()
}

/// 把一封 FETCH 结果翻译成库表要的字段（对齐 mailNet.cjs 的 toMessage）。
fn to_message(fetched: &Fetched) -> Option<Message> {
    let headers = parse_headers(&fetched.header);
    let (from_name, from_addr) = parse_address(&header_of(&headers, "from"));
    let subject_raw = decode_mime_words(&header_of(&headers, "subject"));
    let subject = if subject_raw.trim().is_empty() { "(无主题)".to_string() } else { subject_raw };
    let ctype = {
        let v = header_of(&headers, "content-type");
        if v.trim().is_empty() { "text/plain; charset=utf-8".to_string() } else { v }
    };
    let body_text_latin = latin1(&fetched.body);
    // 单段邮件（非 multipart）的正文解码要依赖顶层 Content-Transfer-Encoding，
    // 这里必须把它一起带进合成报文，否则 base64 / quoted-printable 正文会原样落库。
    let cte_top = header_of(&headers, "content-transfer-encoding");
    let mut raw = format!("Content-Type: {}\r\n", ctype);
    if !cte_top.trim().is_empty() {
        raw.push_str(&format!("Content-Transfer-Encoding: {}\r\n", cte_top.trim()));
    }
    raw.push_str("\r\n");
    raw.push_str(&body_text_latin);
    let part = parse_part(&raw, 0).unwrap_or(Part { text: String::new(), html: String::new() });
    let msg_id_header = header_of(&headers, "message-id").trim().trim_matches(['<', '>']).to_string();
    let msg_id = if msg_id_header.is_empty() {
        format!("imap-{}@{}", fetched.uid, from_addr)
    } else {
        format!("<{}>", msg_id_header)
    };
    let from_name = if from_name.trim().is_empty() {
        if from_addr.is_empty() { "(未知发件人)".to_string() } else { from_addr.clone() }
    } else {
        from_name
    };
    let date = header_of(&headers, "date");
    let sent_at = parse_rfc2822(&date).unwrap_or_else(db::now_ms);
    let flags_low = fetched.flags.to_ascii_lowercase();
    Some(Message {
        uid: fetched.uid.clone(),
        msg_id,
        from_name,
        from_addr,
        to_addrs: parse_address_list(&header_of(&headers, "to")),
        cc_addrs: parse_address_list(&header_of(&headers, "cc")),
        subject,
        body_html: part.html,
        body_text: part.text,
        has_attach: ctype.to_ascii_lowercase().contains("multipart/mixed"),
        sent_at,
        read: flags_low.contains("seen"),
        starred: flags_low.contains("flagged"),
    })
}

// —— 日期解析（RFC 2822 / HTTP 日期，手写避免新增依赖）——

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn month_index(name: &str) -> Option<i64> {
    let low = name.to_ascii_lowercase();
    MONTHS.iter().position(|m| m.to_ascii_lowercase() == low).map(|i| i as i64 + 1)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 时区写成 +0800 / -05:00 / GMT / 常见缩写；解析不了按 0 处理。
fn parse_tz_offset(tz: &str) -> i64 {
    let t = tz.trim();
    if t.is_empty() {
        return 0;
    }
    let sign = if t.starts_with('-') { -1 } else { 1 };
    if t.starts_with('+') || t.starts_with('-') {
        let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 4 {
            if let (Ok(h), Ok(m)) = (digits[..2].parse::<i64>(), digits[2..4].parse::<i64>()) {
                return sign * (h * 60 + m);
            }
        }
        if digits.len() == 2 {
            if let Ok(h) = digits.parse::<i64>() {
                return sign * h * 60;
            }
        }
        return 0;
    }
    match t.to_ascii_uppercase().as_str() {
        "UT" | "UTC" | "GMT" | "Z" => 0,
        "EST" => -300,
        "EDT" => -240,
        "CST" => -360,
        "CDT" => -300,
        "MST" => -420,
        "MDT" => -360,
        "PST" => -480,
        "PDT" => -420,
        _ => 0,
    }
}

fn to_i64(s: &str) -> Option<i64> {
    s.trim().trim_end_matches(',').parse::<i64>().ok()
}

/// `Wed, 21 Oct 2015 07:28:00 +0800` → 毫秒时间戳（解析失败返回 None，由调用方兜底）。
fn parse_rfc2822(value: &str) -> Option<i64> {
    let text = value.replace('\n', " ").replace('\r', " ");
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = text.split_whitespace().collect();
    // 去掉可选的星期前缀 "Wed,"
    if let Some(first) = parts.first() {
        let t = first.trim_end_matches(',');
        let is_weekday = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
            .iter()
            .any(|d| t.to_ascii_lowercase().starts_with(d));
        if is_weekday {
            parts.remove(0);
        }
    }
    if parts.len() < 4 {
        return None;
    }
    let day = to_i64(parts[0])?;
    let month = month_index(parts[1])?;
    let year_raw = to_i64(parts[2])?;
    let year = if year_raw < 100 {
        if year_raw < 70 { 2000 + year_raw } else { 1900 + year_raw }
    } else {
        year_raw
    };
    let clock: Vec<&str> = parts[3].split(':').collect();
    let hour = to_i64(clock.first()?)?;
    let minute = clock.get(1).and_then(|v| to_i64(v)).unwrap_or(0);
    let second = clock.get(2).and_then(|v| to_i64(v)).unwrap_or(0);
    let tz = parts.get(4).map(|v| parse_tz_offset(v)).unwrap_or(0);
    let days = days_from_civil(year, month, day);
    let utc_secs = days * 86_400 + hour * 3600 + minute * 60 + second - tz * 60;
    Some(utc_secs * 1000)
}
// —— SMTP 客户端 ——

/// SMTP 多行响应的最后一行是 `250 xxx`（第 4 个字符是空格），以此判断读够。
fn is_final_status(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() >= 4 && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[2].is_ascii_digit() && b[3] == b' '
}

fn status_code(line: &str) -> String {
    let b = line.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[2].is_ascii_digit() {
        String::from_utf8_lossy(&b[..3]).to_string()
    } else {
        String::new()
    }
}

struct Smtp {
    conn: Conn,
}

impl Smtp {
    /// 465 隐式 TLS；其他端口明文 EHLO → STARTTLS → 再 EHLO（对齐 mailNet.cjs）。
    fn open(host: &str, port: u16, user: &str, pass: &str) -> Result<Smtp, ApiError> {
        let implicit = port == 465;
        let conn = Conn::open(host, port, implicit)?;
        let mut smtp = Smtp { conn };
        let greeting = smtp.read_reply()?;
        let status = greeting.lines.first().map(|(l, _)| l.clone()).unwrap_or_default();
        if !status.starts_with("220") {
            smtp.conn.close();
            return Err(ApiError::new(
                "SMTP_FAILED",
                &format!("SMTP 服务器未就绪：{}", err_text(&reply_detail(&greeting))),
            ));
        }
        smtp.expect("EHLO dashboard.local", "250", "SMTP_FAILED", "EHLO 失败")?;
        if !implicit {
            smtp.expect("STARTTLS", "220", "SMTP_TLS_FAILED", "STARTTLS 失败")?;
            smtp.conn.upgrade()?;
            smtp.expect("EHLO dashboard.local", "250", "SMTP_FAILED", "EHLO 失败")?;
        }
        smtp.auth(user, pass)?;
        Ok(smtp)
    }

    fn read_reply(&mut self) -> Result<Reply, ApiError> {
        let lines = self.conn.read_until(is_final_status)?;
        Ok(Reply { lines })
    }

    fn expect(&mut self, text: &str, prefix: &str, code: &str, label: &str) -> Result<Reply, ApiError> {
        if !text.is_empty() {
            self.conn.write_str(&format!("{}\r\n", text))?;
        }
        let reply = self.read_reply()?;
        let status = reply.lines.last().map(|(l, _)| l.clone()).unwrap_or_default();
        if !status.starts_with(prefix) {
            return Err(ApiError::new(
                code,
                &format!("{}：{}", label, err_text(&reply_detail(&reply))),
            ));
        }
        Ok(reply)
    }

    fn auth(&mut self, user: &str, pass: &str) -> Result<(), ApiError> {
        let token = STANDARD.encode(format!("\0{}\0{}", user, pass).as_bytes());
        self.conn.write_str(&format!("AUTH PLAIN {}\r\n", token))?;
        let reply = self.read_reply()?;
        let status = reply.lines.last().map(|(l, _)| l.clone()).unwrap_or_default();
        let code = status_code(&status);
        // 235 认证成功；503 表示已认证（服务器不要求重复认证），也视为通过
        if code == "235" || code == "503" {
            return Ok(());
        }
        Err(ApiError::new(
            "SMTP_AUTH_FAILED",
            &format!("SMTP 认证失败：{}", auth_text(&reply_detail(&reply))),
        ))
    }

    fn send_message(
        &mut self,
        from_addr: &str,
        to_addrs: &[String],
        cc_addrs: &[String],
        mime: &str,
    ) -> Result<(), ApiError> {
        self.expect(&format!("MAIL FROM:<{}>", from_addr), "2", "SMTP_SEND_FAILED", "MAIL FROM 被拒绝")?;
        for addr in to_addrs.iter().chain(cc_addrs.iter()) {
            self.expect(&format!("RCPT TO:<{}>", addr), "2", "SMTP_SEND_FAILED", "收件人被拒绝")?;
        }
        self.expect("DATA", "354", "SMTP_SEND_FAILED", "DATA 被拒绝")?;
        // 行首的 '.' 必须加一个点，否则服务器会当成结束标记
        let stuffed: Vec<String> = mime
            .split("\r\n")
            .map(|line| if line.starts_with('.') { format!(".{}", line) } else { line.to_string() })
            .collect();
        let payload = format!("{}\r\n.\r\n", stuffed.join("\r\n"));
        self.conn.write_str(&payload)?;
        self.expect("", "250", "SMTP_SEND_FAILED", "服务器未接受邮件正文")?;
        Ok(())
    }

    fn close(&mut self) {
        let _ = self.expect("QUIT", "221", "SMTP_QUIT_FAILED", "退出被拒绝");
        self.conn.close();
    }
}

/// 非 ASCII 头字段用 RFC 2047 的 base64 编码字（中文主题／发件人名）。
fn encode_mime_word(value: &str) -> String {
    let ascii_only = value.chars().all(|c| (' '..='~').contains(&c));
    if ascii_only {
        return value.to_string();
    }
    format!("=?UTF-8?B?{}?=", STANDARD.encode(value.as_bytes()))
}

fn wrap76(encoded: &str) -> String {
    let chars: Vec<char> = encoded.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let end = (i + 76).min(chars.len());
        out.push(chars[i..end].iter().collect());
        i = end;
    }
    out.join("\r\n")
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

fn http_date(ms: i64) -> String {
    let total_secs = ms.div_euclid(1000);
    let days = total_secs.div_euclid(86_400);
    let secs = total_secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let weekday = (days + 4).rem_euclid(7) as usize;
    let month = MONTHS.get((m - 1).max(0) as usize).copied().unwrap_or("Jan");
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        WEEKDAYS.get(weekday).copied().unwrap_or("Thu"),
        d,
        month,
        y,
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// 纯文本 MIME 报文：UTF-8 + base64 正文，避免中文被服务器按 7bit 截断。
fn build_mime(
    from_name: &str,
    from_addr: &str,
    to_addrs: &[String],
    cc_addrs: &[String],
    subject: &str,
    text: &str,
) -> String {
    let from = if from_name.trim().is_empty() {
        from_addr.to_string()
    } else {
        format!("{} <{}>", encode_mime_word(from_name.trim()), from_addr)
    };
    let mut head = String::new();
    head.push_str(&format!("From: {}\r\n", from));
    head.push_str(&format!("To: {}\r\n", to_addrs.join(", ")));
    if !cc_addrs.is_empty() {
        head.push_str(&format!("Cc: {}\r\n", cc_addrs.join(", ")));
    }
    head.push_str(&format!("Subject: {}\r\n", encode_mime_word(subject)));
    head.push_str(&format!("Date: {}\r\n", http_date(db::now_ms())));
    head.push_str("MIME-Version: 1.0\r\n");
    head.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
    head.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
    head.push_str(&wrap76(&STANDARD.encode(text.as_bytes())));
    head
}

/// 连接测试用：能登录即可，不做收发。
fn imap_ping(host: &str, port: u16, user: &str, pass: &str) -> Result<(), ApiError> {
    let mut imap = Imap::open(host, port, user, pass)?;
    imap.close();
    Ok(())
}

fn smtp_ping(host: &str, port: u16, user: &str, pass: &str) -> Result<(), ApiError> {
    let mut smtp = Smtp::open(host, port, user, pass)?;
    smtp.close();
    Ok(())
}
// —— 落库与对外接口 ——

const ACCOUNT_COLUMNS: &str =
    "id,alias,email,protocol,imap_host,imap_port,smtp_host,smtp_port,username,secret_enc,sync_days,enabled,last_sync_at";

#[derive(Clone)]
struct Account {
    id: String,
    email: String,
    protocol: String,
    imap_host: String,
    imap_port: Option<i64>,
    smtp_host: String,
    smtp_port: Option<i64>,
    username: String,
    secret_enc: String,
}

fn field_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn field_trim(v: &Value, key: &str) -> String {
    field_str(v, key).trim().to_string()
}

/// 字符串数组字段：前端传数组，也容忍逗号分隔字符串。
fn str_list(v: &Value, key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    match v.get(key) {
        Some(Value::Array(items)) => {
            for item in items {
                if let Some(s) = item.as_str() {
                    let t = s.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            for part in s.split(',') {
                let t = part.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
        }
        _ => {}
    }
    out
}

fn account_row(conn: &Connection, id: &str) -> Result<Option<Account>, ApiError> {
    let row = db::query_one(
        conn,
        &format!("SELECT {} FROM mail_account WHERE id = ?", ACCOUNT_COLUMNS),
        &[db::arg(Some(id.to_string()))],
    )?;
    Ok(row.map(|r| Account {
        id: field_str(&r, "id"),
        email: field_str(&r, "email"),
        protocol: {
            let p = field_str(&r, "protocol");
            if p.is_empty() { "imap".to_string() } else { p }
        },
        imap_host: field_str(&r, "imapHost"),
        imap_port: r.get("imapPort").and_then(|v| v.as_i64()),
        smtp_host: field_str(&r, "smtpHost"),
        smtp_port: r.get("smtpPort").and_then(|v| v.as_i64()),
        username: field_str(&r, "username"),
        secret_enc: field_str(&r, "secretEnc"),
    }))
}

fn require_account(conn: &Connection, id: &str) -> Result<Account, ApiError> {
    if id.trim().is_empty() {
        return Err(ApiError::new("ACCOUNT_ID_REQUIRED", "缺少账户 ID"));
    }
    account_row(conn, id.trim())?.ok_or_else(|| ApiError::new("MAIL_ACCOUNT_NOT_FOUND", "邮件账户不存在"))
}

/// 授权码解密；account.secret_enc 存的是 {"plain":"..."}。
fn secret_of(acct: &Account) -> String {
    unpack_secret(&acct.secret_enc).trim().to_string()
}

/// 登录名优先 username，其次 email（mail.cjs 的 userOf）。
fn username_of(acct: &Account) -> String {
    let u = acct.username.trim();
    if !u.is_empty() {
        return u.to_string();
    }
    acct.email.trim().to_string()
}

fn imap_port_of(acct: &Account) -> u16 {
    acct.imap_port.filter(|p| *p > 0).map(|p| p as u16).unwrap_or(993)
}

fn smtp_port_of(acct: &Account) -> u16 {
    acct.smtp_port.filter(|p| *p > 0).map(|p| p as u16).unwrap_or(465)
}

/// 文件夹 id：查不到时按默认名称补建（对齐 mail.cjs 的 folderIdOf）。
fn folder_id_of(conn: &Connection, account_id: &str, kind: &str, auto_create: bool) -> Result<String, ApiError> {
    if let Some(row) = db::query_one(
        conn,
        "SELECT id FROM mail_folder WHERE account_id = ? AND kind = ? ORDER BY rowid ASC",
        &[db::arg(Some(account_id.to_string())), db::arg(Some(kind.to_string()))],
    )? {
        if let Some(id) = row.get("id").and_then(|v| v.as_str()) {
            return Ok(id.to_string());
        }
    }
    if !auto_create {
        return Ok(String::new());
    }
    let name = DEFAULT_FOLDERS
        .iter()
        .find(|(_, k)| *k == kind)
        .map(|(n, _)| *n)
        .unwrap_or("自定义文件夹");
    let id = db::uid("fld");
    db::exec(
        conn,
        "INSERT INTO mail_folder (id,account_id,name,kind,unread_count) VALUES (?,?,?,?,0)",
        &[
            db::arg(Some(id.clone())),
            db::arg(Some(account_id.to_string())),
            db::arg(Some(name.to_string())),
            db::arg(Some(kind.to_string())),
        ],
    )?;
    Ok(id)
}

fn recount(conn: &Connection, folder_id: &str) -> Result<(), ApiError> {
    if folder_id.is_empty() {
        return Ok(());
    }
    db::exec(
        conn,
        "UPDATE mail_folder SET unread_count = (SELECT COUNT(*) FROM mail WHERE folder_id = ? AND read = 0) WHERE id = ?",
        &[db::arg(Some(folder_id.to_string())), db::arg(Some(folder_id.to_string()))],
    )?;
    Ok(())
}

/// 列表摘要：空白压缩后取前 120 个字符。
fn snippet_of(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !collapsed.is_empty() {
            collapsed.push(' ');
        }
        space = false;
        collapsed.push(ch);
    }
    collapsed.chars().take(120).collect()
}

/// 只有一层 div/br 包裹的「伪 HTML」，存库时按纯文本处理（mail.cjs 的 isWrappedPlainHtml）。
fn is_wrapped_plain_html(html: &str) -> bool {
    let chars: Vec<char> = html.trim().chars().collect();
    if chars.is_empty() {
        return false;
    }
    let mut i = 0;
    let mut seen_div = false;
    while i < chars.len() {
        if chars[i] != '<' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut closing = false;
        if j < chars.len() && chars[j] == '/' {
            closing = true;
            j += 1;
        }
        let mut name = String::new();
        while j < chars.len() && chars[j].is_ascii_alphabetic() {
            name.push(chars[j].to_ascii_lowercase());
            j += 1;
        }
        while j < chars.len() && chars[j] != '>' {
            j += 1;
        }
        match name.as_str() {
            "br" => {}
            "div" => {
                if !closing {
                    seen_div = true;
                }
            }
            _ => return false,
        }
        if j >= chars.len() {
            return false;
        }
        i = j + 1;
    }
    seen_div
}

fn accounts_value(conn: &Connection) -> Result<Value, ApiError> {
    Ok(Value::Array(db::query(
        conn,
        &format!("SELECT {} FROM mail_account ORDER BY alias ASC", ACCOUNT_COLUMNS),
        &[],
    )?))
}

/// IMAP 同步：网络阶段在事务外，落库一次性提交。
/// 同步任务的前半段：校验账户与参数（纯数据库，毫秒级）。
pub struct SyncPlan {
    acct: Account,
    limit: usize,
}

fn sync_prepare(conn: &Connection, account_id: &str, limit: usize) -> Result<SyncPlan, ApiError> {
    let acct = require_account(conn, account_id)?;
    if acct.protocol != "imap" {
        return Err(ApiError::new("PROTOCOL_NOT_SUPPORTED", "当前账户协议不是 IMAP，无法同步"));
    }
    if acct.imap_host.trim().is_empty() {
        return Err(ApiError::new("IMAP_HOST_REQUIRED", "缺少 IMAP 服务器地址"));
    }
    if secret_of(&acct).is_empty() {
        return Err(ApiError::new("SECRET_REQUIRED", "缺少授权码：请先填写邮箱授权码"));
    }
    if !username_of(&acct).contains('@') {
        return Err(ApiError::new(
            "USERNAME_NOT_EMAIL",
            "用户名需填完整邮箱地址（如 name@qq.com）",
        ));
    }
    let limit = if limit == 0 { 50 } else { limit.min(50) };
    Ok(SyncPlan { acct, limit })
}

/// 中间段：连 IMAP 收信。**不碰数据库**，可能几十秒，调用方必须已释放库锁。
fn sync_fetch(plan: &SyncPlan) -> Result<Vec<Message>, ApiError> {
    let secret = secret_of(&plan.acct);
    let user = username_of(&plan.acct);
    let port = imap_port_of(&plan.acct);
    let host = plan.acct.imap_host.trim().to_string();
    let mut imap = Imap::open(&host, port, &user, &secret)?;
    let messages = imap.fetch_inbox(plan.limit, UNSEEN_LIMIT);
    imap.close();
    messages
}

/// 后半段：把抓到的信件一次性落库。
fn sync_store(conn: &Connection, acct: &Account, messages: &[Message]) -> Result<(i64, i64), ApiError> {
    db::with_tx(conn, |c| {
        let inbox = folder_id_of(c, &acct.id, "inbox", true)?;
        // 演示/夹具数据在真实同步时清掉，否则会与新邮件混在一起
        db::exec(
            c,
            "DELETE FROM mail WHERE account_id = ? AND msg_id LIKE '<fixture-%@dashboard.local>'",
            &[db::arg(Some(acct.id.clone()))],
        )?;
        let mut added = 0i64;
        let mut updated = 0i64;
        let now = db::now_ms();
        for m in messages {
            let existing = db::query_one(
                c,
                "SELECT id FROM mail WHERE account_id = ? AND msg_id = ?",
                &[db::arg(Some(acct.id.clone())), db::arg(Some(m.msg_id.clone()))],
            )?;
            if let Some(row) = existing {
                let mail_id = field_str(&row, "id");
                let html = if m.body_html.trim().is_empty() || is_wrapped_plain_html(&m.body_html) {
                    Value::Null
                } else {
                    Value::String(m.body_html.clone())
                };
                // 只刷内容，不覆盖用户已读/未读状态
                db::exec(
                    c,
                    "UPDATE mail SET subject = ?,snippet = ?,body_text = ?,body_html = ?,starred = ? WHERE id = ?",
                    &[
                        db::arg(Some(m.subject.clone())),
                        db::arg(Some(snippet_of(&m.body_text))),
                        db::arg(Some(m.body_text.clone())),
                        html,
                        db::argb(Some(m.starred)),
                        db::arg(Some(mail_id)),
                    ],
                )?;
                updated += 1;
                continue;
            }
            let tomb = db::query_one(
                c,
                "SELECT 1 AS hit FROM mail_deleted WHERE account_id = ? AND msg_id = ?",
                &[db::arg(Some(acct.id.clone())), db::arg(Some(m.msg_id.clone()))],
            )?;
            if tomb.is_some() {
                continue;
            }
            let html = if m.body_html.trim().is_empty() || is_wrapped_plain_html(&m.body_html) {
                Value::Null
            } else {
                Value::String(m.body_html.clone())
            };
            let mail_id = db::uid("mail");
            db::exec(
                c,
                "INSERT INTO mail (id,account_id,folder_id,uid,msg_id,from_name,from_addr,to_addrs,cc_addrs,subject,snippet,body_html,body_text,has_attach,sent_at,read,starred,important,labels) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    db::arg(Some(mail_id)),
                    db::arg(Some(acct.id.clone())),
                    db::arg(Some(inbox.clone())),
                    db::arg(Some(m.uid.clone())),
                    db::arg(Some(m.msg_id.clone())),
                    db::arg(Some(m.from_name.clone())),
                    db::arg(Some(m.from_addr.clone())),
                    db::arg(Some(json!(&m.to_addrs).to_string())),
                    db::arg(Some(json!(&m.cc_addrs).to_string())),
                    db::arg(Some(m.subject.clone())),
                    db::arg(Some(snippet_of(&m.body_text))),
                    html,
                    db::arg(Some(m.body_text.clone())),
                    db::argb(Some(m.has_attach)),
                    db::argi(Some(m.sent_at.max(1))),
                    db::argb(Some(m.read)),
                    db::argb(Some(m.starred)),
                    db::argb(Some(false)),
                    db::arg(Some("[]".to_string())),
                ],
            )?;
            added += 1;
        }
        recount(c, &inbox)?;
        db::exec(
            c,
            "UPDATE mail_account SET last_sync_at = ? WHERE id = ?",
            &[db::argi(Some(now)), db::arg(Some(acct.id.clone()))],
        )?;
        Ok((added, updated))
    })
}

pub fn sync_account(conn: &Connection, account_id: &str, limit: usize) -> Result<Value, ApiError> {
    let plan = sync_prepare(conn, account_id, limit)?;
    let messages = sync_fetch(&plan)?;
    let (added, updated) = sync_store(conn, &plan.acct, &messages)?;
    Ok(json!({
        "ok": true,
        "accountId": plan.acct.id,
        "added": added,
        "updated": updated,
        "total": messages.len() as i64,
    }))
}

/// 发信：有 SMTP 主机且有收件人才真正投递，其余情况只落本地「已发送」。
/// 发信任务：参数与 MIME 都已就绪，只剩投递与落库两段。
struct SendPlan {
    acct: Account,
    to_addrs: Vec<String>,
    cc_addrs: Vec<String>,
    subject: String,
    body_text: String,
    body_html: String,
    snippet: String,
    important: bool,
    labels: Value,
    from_addr: String,
    mime: String,
    online: bool,
    acct_id: String,
}

fn send_prepare(conn: &Connection, dto: &Value) -> Result<SendPlan, ApiError> {
    let acct = require_account(conn, &field_str(dto, "accountId"))?;
    let to_addrs = str_list(dto, "toAddrs");
    let cc_addrs = str_list(dto, "ccAddrs");
    let subject_raw = field_trim(dto, "subject");
    let subject = if subject_raw.is_empty() { "(无主题)".to_string() } else { subject_raw };
    let body_text = field_str(dto, "bodyText");
    let from_addr = if acct.email.trim().is_empty() { field_trim(dto, "fromAddr") } else { acct.email.trim().to_string() };
    let online = !acct.smtp_host.trim().is_empty() && !to_addrs.is_empty();
    if online && secret_of(&acct).is_empty() {
        return Err(ApiError::new("SECRET_REQUIRED", "缺少授权码：请在账户设置里补填后重试"));
    }
    let mime = if online {
        build_mime("我", &from_addr, &to_addrs, &cc_addrs, &subject, &body_text)
    } else {
        String::new()
    };

    let html_input = field_trim(dto, "bodyHtml");
    let body_html = if html_input.is_empty() {
        format!("<div>{}</div>", body_text.replace('\n', "<br>"))
    } else {
        html_input
    };
    let snippet = {
        let given = field_trim(dto, "snippet");
        if given.is_empty() { snippet_of(&body_text) } else { given }
    };
    let important = dto.get("important").and_then(|v| v.as_bool()).unwrap_or(false);
    let labels = dto.get("labels").cloned().filter(|v| v.is_array()).unwrap_or_else(|| json!([]));
    let acct_id = acct.id.clone();
    Ok(SendPlan {
        acct,
        to_addrs,
        cc_addrs,
        subject,
        body_text,
        body_html,
        snippet,
        important,
        labels,
        from_addr,
        mime,
        online,
        acct_id,
    })
}

/// 投递阶段：只发 SMTP，不碰数据库。
fn send_deliver(plan: &SendPlan) -> Result<bool, ApiError> {
    if !plan.online {
        return Ok(false);
    }
    let secret = secret_of(&plan.acct);
    let user = username_of(&plan.acct);
    let port = smtp_port_of(&plan.acct);
    let smtp_host = plan.acct.smtp_host.trim().to_string();
    let mut smtp = Smtp::open(&smtp_host, port, &user, &secret)?;
    let send_result = smtp.send_message(&plan.from_addr, &plan.to_addrs, &plan.cc_addrs, &plan.mime);
    smtp.close();
    send_result?;
    Ok(true)
}

fn send_store(conn: &Connection, plan: &SendPlan, dto: &Value, delivered: bool) -> Result<String, ApiError> {
    let account_id = plan.acct_id.clone();
    let mail_id = db::uid("mail");
    let to_addrs = plan.to_addrs.clone();
    let cc_addrs = plan.cc_addrs.clone();
    let subject = plan.subject.clone();
    let snippet = plan.snippet.clone();
    let body_html = plan.body_html.clone();
    let body_text = plan.body_text.clone();
    let important = plan.important;
    let labels = plan.labels.clone();
    let from_addr = plan.from_addr.clone();
    let mail_id_for_tx = mail_id.clone();
    db::with_tx(conn, |c| {
        let sent = folder_id_of(c, &account_id, "sent", true)?;
        db::exec(
            c,
            "INSERT INTO mail (id,account_id,folder_id,uid,msg_id,from_name,from_addr,to_addrs,cc_addrs,subject,snippet,body_html,body_text,has_attach,sent_at,read,starred,important,labels) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            &[
                db::arg(Some(mail_id_for_tx.clone())),
                db::arg(Some(account_id.clone())),
                db::arg(Some(sent.clone())),
                db::arg(Some(format!("local-{}", db::uid("u")))),
                db::arg(Some(format!("<{}@dashboard.local>", db::uid("msg")))),
                db::arg(Some("我".to_string())),
                db::arg(Some(from_addr.clone())),
                db::arg(Some(json!(to_addrs).to_string())),
                db::arg(Some(json!(cc_addrs).to_string())),
                db::arg(Some(subject.clone())),
                db::arg(Some(snippet.clone())),
                db::arg(Some(body_html.clone())),
                db::arg(Some(body_text.clone())),
                db::argb(Some(false)),
                db::argi(Some(db::now_ms())),
                db::argb(Some(true)),
                db::argb(Some(false)),
                db::argb(Some(important)),
                db::arg(Some(labels.to_string())),
            ],
        )?;
        if let Some(atts) = dto.get("attachments").and_then(|v| v.as_array()) {
            for att in atts {
                let filename = field_trim(att, "filename");
                if filename.is_empty() {
                    continue;
                }
                let size = att.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
                db::exec(
                    c,
                    "INSERT INTO mail_attachment (id,mail_id,filename,size,local_path) VALUES (?,?,?,?,?)",
                    &[
                        db::arg(Some(db::uid("att"))),
                        db::arg(Some(mail_id_for_tx.clone())),
                        db::arg(Some(filename)),
                        db::argi(Some(size)),
                        db::arg(att.get("localPath").and_then(|v| v.as_str()).map(|s| s.to_string())),
                    ],
                )?;
            }
        }
        recount(c, &sent)?;
        Ok(())
    })?;
    let _ = delivered;
    Ok(mail_id)
}

pub fn send_mail(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let plan = send_prepare(conn, dto)?;
    let delivered = send_deliver(&plan)?;
    let mail_id = send_store(conn, &plan, dto, delivered)?;
    Ok(json!({ "ok": true, "id": mail_id, "delivered": delivered }))
}

/// 存草稿：带 id 且存在则更新，否则在「草稿箱」新建一条。
pub fn save_draft(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let acct = require_account(conn, &field_str(dto, "accountId"))?;
    let to_addrs = str_list(dto, "toAddrs");
    let cc_addrs = str_list(dto, "ccAddrs");
    let subject = field_trim(dto, "subject");
    let body_text = field_str(dto, "bodyText");
    let body_html = field_str(dto, "bodyHtml");
    let labels = dto.get("labels").cloned().filter(|v| v.is_array()).unwrap_or_else(|| json!([]));
    let snippet = {
        let given = field_trim(dto, "snippet");
        if given.is_empty() { snippet_of(&body_text) } else { given }
    };
    let existing_id = {
        let v = field_trim(dto, "id");
        if v.is_empty() { None } else { Some(v) }
    };
    let account_id = acct.id.clone();
    let from_addr = if acct.email.trim().is_empty() { String::new() } else { acct.email.trim().to_string() };

    let mail_id = db::with_tx(conn, |c| {
        let draft = folder_id_of(c, &account_id, "draft", true)?;
        let mut id = existing_id.clone();
        if let Some(cur) = id.clone() {
            let found = db::query_one(c, "SELECT id FROM mail WHERE id = ?", &[db::arg(Some(cur))])?;
            if found.is_none() {
                id = None;
            }
        }
        match id {
            Some(id) => {
                db::exec(
                    c,
                    "UPDATE mail SET subject = ?,snippet = ?,body_html = ?,body_text = ?,to_addrs = ?,cc_addrs = ?,labels = ? WHERE id = ?",
                    &[
                        db::arg(Some(subject.clone())),
                        db::arg(Some(snippet.clone())),
                        db::arg(Some(body_html.clone())),
                        db::arg(Some(body_text.clone())),
                        db::arg(Some(json!(to_addrs).to_string())),
                        db::arg(Some(json!(cc_addrs).to_string())),
                        db::arg(Some(labels.to_string())),
                        db::arg(Some(id.clone())),
                    ],
                )?;
                Ok(id)
            }
            None => {
                let id = db::uid("mail");
                db::exec(
                    c,
                    "INSERT INTO mail (id,account_id,folder_id,uid,msg_id,from_name,from_addr,to_addrs,cc_addrs,subject,snippet,body_html,body_text,has_attach,sent_at,read,starred,important,labels) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    &[
                        db::arg(Some(id.clone())),
                        db::arg(Some(account_id.clone())),
                        db::arg(Some(draft.clone())),
                        db::arg(Some(format!("draft-{}", db::uid("u")))),
                        db::arg(Some(format!("<{}@dashboard.local>", db::uid("msg")))),
                        db::arg(Some("我".to_string())),
                        db::arg(Some(from_addr.clone())),
                        db::arg(Some(json!(to_addrs).to_string())),
                        db::arg(Some(json!(cc_addrs).to_string())),
                        db::arg(Some(subject.clone())),
                        db::arg(Some(snippet.clone())),
                        db::arg(Some(body_html.clone())),
                        db::arg(Some(body_text.clone())),
                        db::argb(Some(false)),
                        db::argi(Some(db::now_ms())),
                        db::argb(Some(true)),
                        db::argb(Some(false)),
                        db::argb(Some(false)),
                        db::arg(Some(labels.to_string())),
                    ],
                )?;
                recount(c, &draft)?;
                Ok(id)
            }
        }
    })?;

    Ok(json!({ "ok": true, "id": mail_id }))
}

/// 账号脱敏：保留前两位与域名，便于用户确认到底在用哪个账号登录。
fn mask_user(user: &str) -> String {
    let u = user.trim();
    if u.is_empty() {
        return String::new();
    }
    match u.split_once('@') {
        Some((name, domain)) => {
            let head: String = name.chars().take(2).collect();
            format!("{}***@{}", head, domain)
        }
        None => u.chars().take(2).collect(),
    }
}

/// 连接测试：不抛错，把 IMAP / SMTP 两段结果都带给界面。
/// 连接测试的参数集合；准备工作只读账户与入参，不发网络。
struct TestPlan {
    imap_host: String,
    imap_port: u16,
    smtp_host: String,
    smtp_port: u16,
    user: String,
    secret: String,
}

/// 准备阶段：返回 Ok(Err(json)) 表示参数不足、直接把结果交给前端（不抛异常）。
fn test_prepare(conn: &Connection, dto: &Value) -> Result<Result<TestPlan, Value>, ApiError> {
    let dto_id = field_trim(dto, "id");
    let acct = if dto_id.is_empty() { None } else { account_row(conn, &dto_id)? };
    let mut secret = field_trim(dto, "secret");
    if secret.is_empty() {
        if let Some(a) = acct.as_ref() {
            secret = secret_of(a);
        }
    }
    if secret.is_empty() {
        return Ok(Err(json!({
            "ok": false,
            "code": "SECRET_REQUIRED",
            "message": "缺少授权码：新增账户请先填写，编辑账户可留空复用原授权码",
            "imap": { "ok": false, "message": "未测试" },
            "smtp": { "ok": false, "message": "未测试" },
        })));
    }
    let imap_host = {
        let v = field_trim(dto, "imapHost");
        if v.is_empty() { acct.as_ref().map(|a| a.imap_host.clone()).unwrap_or_default() } else { v }
    };
    let smtp_host = {
        let v = field_trim(dto, "smtpHost");
        if v.is_empty() { acct.as_ref().map(|a| a.smtp_host.clone()).unwrap_or_default() } else { v }
    };
    let imap_port = dto
        .get("imapPort")
        .and_then(|v| v.as_i64())
        .filter(|p| *p > 0)
        .or_else(|| acct.as_ref().and_then(|a| a.imap_port))
        .unwrap_or(993);
    let smtp_port = dto
        .get("smtpPort")
        .and_then(|v| v.as_i64())
        .filter(|p| *p > 0)
        .or_else(|| acct.as_ref().and_then(|a| a.smtp_port))
        .unwrap_or(465);
    let user = {
        let mut u = field_trim(dto, "username");
        if u.is_empty() {
            u = acct.as_ref().map(|a| a.username.trim().to_string()).unwrap_or_default();
        }
        if u.is_empty() {
            u = field_trim(dto, "email");
        }
        if u.is_empty() {
            u = acct.as_ref().map(|a| a.email.trim().to_string()).unwrap_or_default();
        }
        u
    };
    if imap_host.trim().is_empty() && smtp_host.trim().is_empty() {
        return Ok(Err(json!({
            "ok": false,
            "code": "HOST_REQUIRED",
            "message": "请先填写 IMAP 或 SMTP 服务器地址",
            "imap": { "ok": false, "message": "未测试" },
            "smtp": { "ok": false, "message": "未测试" },
        })));
    }
    if !user.contains('@') {
        return Ok(Err(json!({
            "ok": false,
            "code": "USERNAME_NOT_EMAIL",
            "message": "用户名必须是完整邮箱地址（如 name@qq.com）：QQ/163 不接受纯数字或纯名字的账号",
            "imap": { "ok": false, "message": "未测试" },
            "smtp": { "ok": false, "message": "未测试" },
        })));
    }
    Ok(Ok(TestPlan {
        imap_host,
        imap_port: imap_port as u16,
        smtp_host,
        smtp_port: smtp_port as u16,
        user,
        secret,
    }))
}

/// 测试阶段：两次网络握手，不碰数据库。
fn test_run(plan: &TestPlan) -> Value {
    let mut parts: Vec<String> = Vec::new();
    let mut first_code = String::new();
    let imap_ok = if plan.imap_host.trim().is_empty() {
        parts.push("IMAP 未填写".to_string());
        true
    } else {
        match imap_ping(plan.imap_host.trim(), plan.imap_port, &plan.user, &plan.secret) {
            Ok(()) => {
                parts.push(format!("IMAP 通过：{}:{}", plan.imap_host.trim(), plan.imap_port));
                true
            }
            Err(e) => {
                parts.push(format!("IMAP 失败：{}", e.message));
                if first_code.is_empty() {
                    first_code = e.code.clone();
                }
                false
            }
        }
    };
    let smtp_ok = if plan.smtp_host.trim().is_empty() {
        parts.push("SMTP 未填写".to_string());
        true
    } else {
        match smtp_ping(plan.smtp_host.trim(), plan.smtp_port, &plan.user, &plan.secret) {
            Ok(()) => {
                parts.push(format!("SMTP 通过：{}:{}", plan.smtp_host.trim(), plan.smtp_port));
                true
            }
            Err(e) => {
                parts.push(format!("SMTP 失败：{}", e.message));
                if first_code.is_empty() {
                    first_code = e.code.clone();
                }
                false
            }
        }
    };

    let mut message = parts.join(" · ");
    if !(imap_ok && smtp_ok) && !plan.user.is_empty() {
        message = format!("{}（登录账号：{}）", message, mask_user(&plan.user));
    }
    let ok = imap_ok && smtp_ok;
    json!({
        "ok": ok,
        "code": if ok { "OK".to_string() } else if first_code.is_empty() { "NETWORK".to_string() } else { first_code },
        "message": message,
        "imap": { "ok": imap_ok, "message": parts.first().cloned().unwrap_or_default() },
        "smtp": { "ok": smtp_ok, "message": parts.get(1).cloned().unwrap_or_default() },
    })
}

pub fn test_account(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    match test_prepare(conn, dto)? {
        Err(early) => Ok(early),
        Ok(plan) => Ok(test_run(&plan)),
    }
}

// —— 账户维护（对齐 mail.cjs 的 addAccount / updateAccount / removeAccount / revealSecret）——

fn ensure_default_folders(conn: &Connection, account_id: &str) -> Result<(), ApiError> {
    for (name, kind) in DEFAULT_FOLDERS.iter() {
        let exists = db::query_one(
            conn,
            "SELECT id FROM mail_folder WHERE account_id = ? AND kind = ?",
            &[db::arg(Some(account_id.to_string())), db::arg(Some((*kind).to_string()))],
        )?;
        if exists.is_none() {
            db::exec(
                conn,
                "INSERT INTO mail_folder (id,account_id,name,kind,unread_count) VALUES (?,?,?,?,0)",
                &[
                    db::arg(Some(db::uid("fld"))),
                    db::arg(Some(account_id.to_string())),
                    db::arg(Some((*name).to_string())),
                    db::arg(Some((*kind).to_string())),
                ],
            )?;
        }
    }
    Ok(())
}

pub fn add_account(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let email = field_trim(dto, "email");
    if email.is_empty() {
        return Err(ApiError::new("EMAIL_REQUIRED", "邮箱地址不能为空"));
    }
    let id = {
        let v = field_trim(dto, "id");
        if v.is_empty() { db::uid("acc") } else { v }
    };
    let alias = {
        let v = field_trim(dto, "alias");
        if v.is_empty() { email.clone() } else { v }
    };
    let protocol = {
        let v = field_trim(dto, "protocol");
        if v.is_empty() { "imap".to_string() } else { v }
    };
    let secret = pack_secret(field_trim(dto, "secret").as_str());
    let sync_days = dto.get("syncDays").and_then(|v| v.as_i64()).unwrap_or(30);
    let enabled = dto.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
    db::with_tx(conn, |c| {
        db::exec(
            c,
            "INSERT INTO mail_account (id,alias,email,protocol,imap_host,imap_port,smtp_host,smtp_port,username,secret_enc,sync_days,enabled,last_sync_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,NULL)",
            &[
                db::arg(Some(id.clone())),
                db::arg(Some(alias.clone())),
                db::arg(Some(email.clone())),
                db::arg(Some(protocol.clone())),
                db::arg(Some(field_trim(dto, "imapHost"))),
                db::argi(dto.get("imapPort").and_then(|v| v.as_i64())),
                db::arg(Some(field_trim(dto, "smtpHost"))),
                db::argi(dto.get("smtpPort").and_then(|v| v.as_i64())),
                db::arg(Some(field_trim(dto, "username"))),
                db::arg(Some(secret)),
                db::argi(Some(sync_days)),
                db::argb(Some(enabled)),
            ],
        )?;
        ensure_default_folders(c, &id)?;
        Ok(())
    })?;
    accounts_value(conn)
}

pub fn update_account(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let id = field_trim(dto, "id");
    if id.is_empty() {
        return Err(ApiError::new("ACCOUNT_ID_REQUIRED", "缺少账户 ID"));
    }
    db::with_tx(conn, |c| {
        if account_row(c, &id)?.is_none() {
            return Err(ApiError::new("MAIL_ACCOUNT_NOT_FOUND", "邮件账户不存在"));
        }
        let mut sets: Vec<&str> = Vec::new();
        let mut args: Vec<Value> = Vec::new();
        if dto.get("alias").is_some() {
            sets.push("alias = ?");
            args.push(db::arg(Some(field_trim(dto, "alias"))));
        }
        if dto.get("email").is_some() {
            let email = field_trim(dto, "email");
            if !email.is_empty() {
                sets.push("email = ?");
                args.push(db::arg(Some(email)));
            }
        }
        if dto.get("protocol").is_some() {
            sets.push("protocol = ?");
            args.push(db::arg(Some(field_trim(dto, "protocol"))));
        }
        if dto.get("imapHost").is_some() {
            sets.push("imap_host = ?");
            args.push(db::arg(Some(field_trim(dto, "imapHost"))));
        }
        if dto.get("imapPort").is_some() {
            sets.push("imap_port = ?");
            args.push(db::argi(dto.get("imapPort").and_then(|v| v.as_i64())));
        }
        if dto.get("smtpHost").is_some() {
            sets.push("smtp_host = ?");
            args.push(db::arg(Some(field_trim(dto, "smtpHost"))));
        }
        if dto.get("smtpPort").is_some() {
            sets.push("smtp_port = ?");
            args.push(db::argi(dto.get("smtpPort").and_then(|v| v.as_i64())));
        }
        if dto.get("username").is_some() {
            sets.push("username = ?");
            args.push(db::arg(Some(field_trim(dto, "username"))));
        }
        if dto.get("syncDays").is_some() {
            sets.push("sync_days = ?");
            args.push(db::argi(dto.get("syncDays").and_then(|v| v.as_i64())));
        }
        if dto.get("enabled").is_some() {
            sets.push("enabled = ?");
            args.push(db::argb(dto.get("enabled").and_then(|v| v.as_bool())));
        }
        // 授权码留空表示不改；填了就重新打包
        let secret = field_trim(dto, "secret");
        if !secret.is_empty() {
            sets.push("secret_enc = ?");
            args.push(db::arg(Some(pack_secret(&secret))));
        }
        if !sets.is_empty() {
            args.push(db::arg(Some(id.clone())));
            db::exec(
                c,
                &format!("UPDATE mail_account SET {} WHERE id = ?", sets.join(",")),
                &args,
            )?;
        }
        Ok(())
    })?;
    accounts_value(conn)
}

pub fn remove_account(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let id = field_trim(dto, "id");
    if id.is_empty() {
        return Err(ApiError::new("ACCOUNT_ID_REQUIRED", "缺少账户 ID"));
    }
    db::with_tx(conn, |c| {
        db::exec(c, "DELETE FROM mail_account WHERE id = ?", &[db::arg(Some(id.clone()))])?;
        db::exec(c, "DELETE FROM mail_deleted WHERE account_id = ?", &[db::arg(Some(id.clone()))])?;
        Ok(())
    })?;
    accounts_value(conn)
}

pub fn reveal_secret(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let acct = require_account(conn, &field_str(dto, "id"))?;
    let value = secret_of(&acct);
    Ok(json!({ "id": acct.id, "value": value }))
}

/// mail 域剩余方法的入口：domains/mail.rs 只做转发。
/// 需要发网络请求的邮件方法：这些方法必须在不持库锁的状态下跑，
/// 否则 IMAP/SMTP 慢的时候整个应用其他操作都要排队等锁（同 feed.refresh 的处理方式）。
pub fn is_network_method(method: &str) -> bool {
    matches!(method, "sync" | "send" | "testAccount")
}

fn lock_conn(state: &crate::AppState) -> Result<std::sync::MutexGuard<'_, Connection>, ApiError> {
    state
        .conn
        .lock()
        .map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))
}

/// 不持锁版本的入口：取数 → 放锁走网络 → 再锁落库。
pub fn handle_detached(state: &crate::AppState, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "sync" => {
            let account_id = field_str(p, "accountId");
            let limit = p.get("limit").and_then(|v| v.as_i64()).unwrap_or(50);
            let plan = {
                let conn = lock_conn(state)?;
                sync_prepare(&conn, &account_id, limit.max(0) as usize)?
            };
            let messages = sync_fetch(&plan)?;
            let conn = lock_conn(state)?;
            let (added, updated) = sync_store(&conn, &plan.acct, &messages)?;
            Ok(json!({
                "ok": true,
                "accountId": plan.acct.id,
                "added": added,
                "updated": updated,
                "total": messages.len() as i64,
            }))
        }
        "send" => {
            let plan = {
                let conn = lock_conn(state)?;
                send_prepare(&conn, p)?
            };
            let delivered = send_deliver(&plan)?;
            let conn = lock_conn(state)?;
            let mail_id = send_store(&conn, &plan, p, delivered)?;
            Ok(json!({ "ok": true, "id": mail_id, "delivered": delivered }))
        }
        "testAccount" => {
            let prepared = {
                let conn = lock_conn(state)?;
                test_prepare(&conn, p)?
            };
            match prepared {
                Err(early) => Ok(early),
                Ok(plan) => Ok(test_run(&plan)),
            }
        }
        other => {
            let conn = lock_conn(state)?;
            handle(&conn, other, p)
        }
    }
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "sync" => {
            let account_id = field_str(p, "accountId");
            let limit = p.get("limit").and_then(|v| v.as_i64()).unwrap_or(50);
            sync_account(conn, &account_id, limit.max(0) as usize)
        }
        "send" => send_mail(conn, p),
        "saveDraft" => save_draft(conn, p),
        "testAccount" => test_account(conn, p),
        "addAccount" => add_account(conn, p),
        "updateAccount" => update_account(conn, p),
        "removeAccount" => remove_account(conn, p),
        "revealSecret" => reveal_secret(conn, p),
        other => Err(ApiError::not_migrated(&format!("mail:{}", other))),
    }
}

/// 后台自动同步：按启用账户逐个各拉一次（读计划、落库各自短持锁，IMAP 握手在锁外）。
///
/// 返回（新增、更新、失败账户+原因），由调用方决定怎么记日志；单个账户失败不影响其他账户。
pub fn auto_sync_all(state: &crate::AppState, limit: usize) -> (i64, i64, Vec<(String, String)>) {
    let ids: Vec<String> = match lock_conn(state) {
        Ok(conn) => db::query(&conn, "SELECT id FROM mail_account WHERE enabled = 1 ORDER BY alias ASC", &[])
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| row.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect(),
        Err(e) => return (0, 0, vec![("db".to_string(), e.message)]),
    };
    let mut added = 0i64;
    let mut updated = 0i64;
    let mut failed: Vec<(String, String)> = Vec::new();
    for id in ids {
        let plan = match lock_conn(state).and_then(|conn| sync_prepare(&conn, &id, limit)) {
            Ok(plan) => plan,
            Err(e) => {
                failed.push((id, e.message));
                continue;
            }
        };
        let messages = match sync_fetch(&plan) {
            Ok(messages) => messages,
            Err(e) => {
                failed.push((id, e.message));
                continue;
            }
        };
        match lock_conn(state).and_then(|conn| sync_store(&conn, &plan.acct, &messages)) {
            Ok((a, u)) => {
                added += a;
                updated += u;
            }
            Err(e) => failed.push((id, e.message)),
        }
    }
    (added, updated, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proxy_endpoint_with_scheme() {
        let (auth, host, port) = proxy_endpoint("http://127.0.0.1:7897").unwrap();
        assert!(auth.is_none());
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 7897);
    }

    #[test]
    fn parses_proxy_endpoint_without_scheme_and_trailing_slash() {
        let (_, host, port) = proxy_endpoint("127.0.0.1:7897/").unwrap();
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 7897);
    }

    #[test]
    fn parses_proxy_endpoint_with_auth() {
        let (auth, host, port) = proxy_endpoint("http://user:pa55@proxy.local:8080").unwrap();
        assert_eq!(auth.as_deref(), Some(STANDARD.encode("user:pa55").as_str()));
        assert_eq!(host, "proxy.local");
        assert_eq!(port, 8080);
    }

    #[test]
    fn rejects_proxy_endpoint_without_port() {
        assert!(proxy_endpoint("http://127.0.0.1").is_err());
        assert!(proxy_endpoint("http://127.0.0.1:abc").is_err());
    }
}
