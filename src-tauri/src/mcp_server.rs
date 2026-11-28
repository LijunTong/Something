//! 最小 MCP Streamable HTTP 服务（对齐 electron/mcp/server.cjs）：
//! 只监听 127.0.0.1，单端点 POST /mcp，JSON-RPC 2.0，只提供 tools 能力，不维护会话、不发 SSE。
//! 手写 HTTP/1.1 是为了不引入 axum/hyper（体积与冷编译时间的取舍），请求体上限 1 MiB。
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::db::ApiError;

const PROTOCOL: &str = "2025-06-18";
const SUPPORTED: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_BODY: usize = 1024 * 1024;
const MAX_HEADER: usize = 64 * 1024;

#[derive(Default)]
pub struct Stats {
    pub calls: AtomicU64,
    pub last_call_at: AtomicU64,
    pub started_at: AtomicU64,
    pub last_tool: Mutex<Option<String>>,
    pub last_error: Mutex<Option<String>>,
}

pub struct Server {
    pub port: u16,
    pub token: String,
    pub stop: Arc<AtomicBool>,
    pub stats: Arc<Stats>,
}

impl Server {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // 自连接一次，把阻塞在 accept() 的线程唤醒，让它读到 stop 标记后退出
        let _ = TcpStream::connect_timeout(
            &format!("127.0.0.1:{}", self.port).parse().unwrap(),
            Duration::from_millis(300),
        );
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 工具清单：与 Electron 版同名同义，schema 直接从 zod 定义翻成 JSON Schema。
fn tools() -> Value {
    let project_ref = json!({
        "type": "object",
        "properties": {
            "key": { "type": "string", "minLength": 1, "maxLength": 64 },
            "name": { "type": "string", "minLength": 1, "maxLength": 80 }
        },
        "additionalProperties": false
    });
    let item = json!({
        "type": "object",
        "properties": {
            "key": { "type": "string", "minLength": 1, "maxLength": 64 },
            "title": { "type": "string", "minLength": 1, "maxLength": 200 },
            "note": { "type": ["string", "null"], "maxLength": 4000 },
            "status": { "enum": ["未开始", "进行中", "已完成"] },
            "done": { "type": "boolean" },
            "priority": { "enum": ["低", "中", "高"] },
            "dueAt": { "type": ["integer", "string", "null"] },
            "labels": { "type": "array", "items": { "type": "string", "maxLength": 40 }, "maxItems": 20 },
            "subtasks": {
                "type": "array",
                "maxItems": 30,
                "items": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string", "minLength": 1, "maxLength": 64 },
                        "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                        "done": { "type": "boolean" }
                    },
                    "required": ["title"]
                }
            }
        },
        "required": ["title"]
    });
    json!([
        {
            "name": "project_plan_write",
            "title": "写入项目计划",
            "description": "把一份项目计划（阶段/任务/子任务）写入应用：项目对应一个清单，计划条目对应待办，subtasks 对应子任务。重复写入同一份计划请保持 item.key 不变，服务端按 key 幂等更新，不会产生重复待办；未显式传入的 status/done/note 不会覆盖用户手动改过的值。mode=replace 时会移除本次未提交、且未被用户完成/投入专注/关联日程的旧条目。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": {
                        "type": "object",
                        "properties": {
                            "key": { "type": "string", "minLength": 1, "maxLength": 64 },
                            "name": { "type": "string", "minLength": 1, "maxLength": 80 },
                            "description": { "type": "string", "maxLength": 2000 },
                            "color": { "type": "string", "maxLength": 32 },
                            "repoPath": { "type": "string", "maxLength": 500 }
                        },
                        "required": ["name"]
                    },
                    "plan": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string", "maxLength": 200 },
                            "summary": { "type": "string", "maxLength": 2000 },
                            "version": { "type": "string", "maxLength": 60 },
                            "items": { "type": "array", "maxItems": 300, "items": item }
                        },
                        "required": ["items"]
                    },
                    "mode": { "enum": ["merge", "replace"] }
                },
                "required": ["project", "plan"]
            }
        },
        {
            "name": "project_plan_read",
            "title": "读取项目计划",
            "description": "按 project.key 或 project.name 读取项目计划：项目信息、revision、进度统计，以及全部计划条目和子任务（子任务带 done 状态与 key）。写入前可先读一次，确认已有 key 与用户改动。",
            "inputSchema": { "type": "object", "properties": { "project": project_ref }, "required": ["project"] }
        },
        {
            "name": "project_plan_item_update",
            "title": "更新计划条目",
            "description": "更新单个计划条目的状态/完成/优先级/截止时间/备注，或更新/新增其中一个子任务（不存在且带 title 时会创建）。只需传要改的字段；done=true 等价于 status=已完成。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project_ref,
                    "key": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "status": { "enum": ["未开始", "进行中", "已完成"] },
                    "done": { "type": "boolean" },
                    "note": { "type": ["string", "null"], "maxLength": 4000 },
                    "priority": { "enum": ["低", "中", "高"] },
                    "dueAt": { "type": ["integer", "string", "null"] },
                    "subtask": {
                        "type": "object",
                        "properties": {
                            "key": { "type": "string", "minLength": 1, "maxLength": 64 },
                            "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                            "done": { "type": "boolean" }
                        }
                    }
                },
                "required": ["project", "key"]
            }
        },
        {
            "name": "project_plan_list",
            "title": "列出项目计划",
            "description": "列出本机所有已接入的项目计划：projectKey、清单名、标题、revision、最近写入时间与完成进度。用于确认项目是否已存在，避免重复建清单。",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn brief_counts(data: &Value) -> Value {
    if let Some(c) = data.get("counts") {
        if c.is_object() {
            return c.clone();
        }
    }
    if let Some(s) = data.get("stats") {
        if s.is_object() {
            return s.clone();
        }
    }
    if let Some(items) = data.get("items").and_then(|v| v.as_array()) {
        return json!({ "items": items.len() });
    }
    Value::Null
}

/// 执行工具：业务失败转成 isError 文本，协议错误交给上层。
fn call_tool(conn: &Connection, name: &str, args: &Value) -> (String, bool, Value) {
    let (method, params) = match name {
        "project_plan_write" => ("writePlan", args.clone()),
        "project_plan_read" => ("readPlan", args.clone()),
        "project_plan_item_update" => ("updatePlanItem", args.clone()),
        "project_plan_list" => ("listPlans", json!({})),
        other => return (format!("METHOD_NOT_FOUND: 未知工具 {}", other), true, Value::Null),
    };
    match crate::domains::project::handle(conn, method, &params) {
        Ok(mut data) => {
            if name == "project_plan_list" {
                data = json!({ "items": data });
            }
            let text = serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string());
            let counts = brief_counts(&data);
            (text, false, counts)
        }
        Err(e) => (format!("{}: {}", e.code, e.message), true, Value::Null),
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn pick_protocol(asked: &str) -> &'static str {
    match SUPPORTED.iter().find(|p| **p == asked) {
        Some(p) => p,
        None => PROTOCOL,
    }
}

fn handle_rpc(conn: &Connection, stats: &Stats, version: &str, msg: &Value) -> Option<Value> {
    let obj = match msg.as_object() {
        Some(o) => o,
        None => return Some(rpc_error(Value::Null, -32600, "Invalid Request")),
    };
    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
    }
    let method = match obj.get("method").and_then(|v| v.as_str()) {
        Some(m) => m.to_string(),
        None => return Some(rpc_error(obj.get("id").cloned().unwrap_or(Value::Null), -32600, "Invalid Request")),
    };
    let id = obj.get("id").cloned();
    let is_notification = id.is_none();
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    let mut result: Option<Value> = None;
    let mut error: Option<(i64, String)> = None;

    if method == "initialize" {
        let asked = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("");
        result = Some(json!({
            "protocolVersion": pick_protocol(asked),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "something-plan", "title": "几件事 · 项目计划", "version": version },
            "instructions": "这是本机待办应用的项目计划接口。一个项目对应一个清单，计划条目是待办。写入前建议先调用 project_plan_read 或 project_plan_list 确认已有 key；重复提交时保持 item.key 稳定，未显式提交的状态不会被覆盖。"
        }));
    } else if method.starts_with("notifications/") {
        return None;
    } else if method == "ping" {
        result = Some(json!({}));
    } else if method == "tools/list" {
        result = Some(json!({ "tools": tools() }));
    } else if method == "tools/call" {
        let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if name.is_empty() {
            error = Some((-32602, "Missing tool name".to_string()));
        } else {
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let (text, is_error, counts) = call_tool(conn, &name, &args);
            if !is_error {
                stats.calls.fetch_add(1, Ordering::SeqCst);
                stats.last_call_at.store(now_ms(), Ordering::SeqCst);
                if let Ok(mut last) = stats.last_tool.lock() {
                    *last = Some(name.clone());
                }
            } else if let Ok(mut last) = stats.last_error.lock() {
                *last = Some(text.clone());
            }
            let _ = counts;
            result = Some(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }));
        }
    } else {
        error = Some((-32601, format!("Method not found: {}", method)));
    }

    if is_notification {
        return None;
    }
    match error {
        Some((code, message)) => Some(rpc_error(id.unwrap_or(Value::Null), code, &message)),
        None => Some(json!({ "jsonrpc": "2.0", "id": id.unwrap_or(Value::Null), "result": result.unwrap_or(Value::Null) })),
    }
}

fn hostname_of(host: &str) -> String {
    let text = host.trim().to_ascii_lowercase();
    if text.starts_with('[') {
        return match text.find(']') {
            Some(end) => text[..=end].to_string(),
            None => text,
        };
    }
    text.split(':').next().unwrap_or("").to_string()
}

fn is_local_host(host: &str) -> bool {
    matches!(hostname_of(host).as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

fn is_local_origin(origin: &str) -> bool {
    let rest = match origin.split_once("://") {
        Some((scheme, rest)) => {
            if scheme != "http" && scheme != "https" {
                return false;
            }
            rest
        }
        None => return false,
    };
    let host = rest.split('/').next().unwrap_or("");
    is_local_host(host)
}

fn safe_equal(a: &str, b: &str) -> bool {
    let x = a.as_bytes();
    let y = b.as_bytes();
    if x.is_empty() || x.len() != y.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..x.len() {
        diff |= x[i] ^ y[i];
    }
    diff == 0
}

fn send_json(stream: &mut TcpStream, code: u16, body: &Value) {
    let text = body.to_string();
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        code,
        if code == 200 { "OK" } else { "Error" },
        text.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.flush();
}

fn send_status(stream: &mut TcpStream, code: u16, reason: &str, extra: &str) {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 0\r\nCache-Control: no-store\r\n{}\r\nConnection: close\r\n\r\n",
        code, reason, extra
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.flush();
}

/// 读一个请求：返回 (方法, 路径, 头列表, body)。
fn read_request(stream: &mut TcpStream) -> Option<(String, String, Vec<(String, String)>, Vec<u8>)> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_sub(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > MAX_HEADER {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split(' ');
    let method = parts.next()?.to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let content_length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY {
        return None;
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    Some((method, path, headers, body))
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

fn serve(stream: &mut TcpStream, token: &str, stats: &Stats, conn: &Arc<Mutex<Connection>>, version: &str) {
    let req = match read_request(stream) {
        Some(r) => r,
        None => {
            send_status(stream, 400, "Bad Request", "");
            return;
        }
    };
    let (method, path, headers, body) = req;
    let header = |name: &str| -> String {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    if !is_local_host(&header("host")) {
        send_json(stream, 403, &json!({ "error": "forbidden host" }));
        return;
    }
    let origin = header("origin");
    if !origin.is_empty() && !is_local_origin(&origin) {
        send_json(stream, 403, &json!({ "error": "forbidden origin" }));
        return;
    }
    if method != "POST" {
        send_status(stream, 405, "Method Not Allowed", "Allow: POST\r\n");
        return;
    }
    let pathname = path.split('?').next().unwrap_or("").to_string();
    if pathname != "/mcp" {
        send_json(stream, 404, &json!({ "error": "not found" }));
        return;
    }
    let auth = header("authorization");
    let bearer = auth
        .strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if token.is_empty() || !safe_equal(&bearer, token) {
        send_status(stream, 401, "Unauthorized", "WWW-Authenticate: Bearer\r\n");
        return;
    }
    let ctype = header("content-type").to_ascii_lowercase();
    if !ctype.starts_with("application/json") {
        send_json(stream, 415, &json!({ "error": "content-type must be application/json" }));
        return;
    }

    let payload: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            send_json(stream, 400, &rpc_error(Value::Null, -32700, "Parse error"));
            return;
        }
    };

    let guard = match conn.lock() {
        Ok(g) => g,
        Err(_) => {
            send_json(stream, 500, &rpc_error(Value::Null, -32603, "database busy"));
            return;
        }
    };

    if let Value::Array(list) = &payload {
        let mut replies: Vec<Value> = Vec::new();
        for item in list {
            if let Some(reply) = handle_rpc(&guard, stats, version, item) {
                replies.push(reply);
            }
        }
        drop(guard);
        if replies.is_empty() {
            send_status(stream, 202, "Accepted", "");
        } else {
            send_json(stream, 200, &Value::Array(replies));
        }
        return;
    }
    let reply = handle_rpc(&guard, stats, version, &payload);
    drop(guard);
    match reply {
        Some(v) => send_json(stream, 200, &v),
        None => send_status(stream, 202, "Accepted", ""),
    }
}

/// 启动服务：绑定 127.0.0.1:port，失败返回 `START_FAILED: ...`。
pub fn start(
    port: u16,
    token: String,
    conn: Arc<Mutex<Connection>>,
    version: String,
) -> Result<Server, String> {
    if !(1024..=65535).contains(&port) {
        return Err("PORT_INVALID: 端口需在 1024-65535 之间".to_string());
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("START_FAILED: {}", e))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(Stats::default());
    stats.started_at.store(now_ms(), Ordering::SeqCst);
    let stop_flag = stop.clone();
    let stats_ref = stats.clone();
    let token_ref = token.clone();
    std::thread::Builder::new()
        .name("mcp-http".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                match incoming {
                    Ok(mut stream) => {
                        let token = token_ref.clone();
                        let stats = stats_ref.clone();
                        let conn = conn.clone();
                        let version = version.clone();
                        // 单线程串行处理：MCP 调用频率低，避免并发写库
                        serve(&mut stream, &token, &stats, &conn, &version);
                    }
                    Err(_) => break,
                }
            }
        })
        .map_err(|e| format!("START_FAILED: {}", e))?;
    Ok(Server { port, token, stop, stats })
}

/// 统计快照供设置页展示。
pub fn stats_snapshot(server: &Server) -> Value {
    json!({
        "calls": server.stats.calls.load(Ordering::SeqCst),
        "lastCallAt": match server.stats.last_call_at.load(Ordering::SeqCst) { 0 => Value::Null, v => json!(v) },
        "startedAt": server.stats.started_at.load(Ordering::SeqCst),
        "lastTool": server.stats.last_tool.lock().ok().and_then(|v| v.clone()),
        "lastError": server.stats.last_error.lock().ok().and_then(|v| v.clone()),
    })
}

/// 转发给 tool 执行层用（保留给后续扩展：目前只用到项目计划四个工具）。
pub type ToolResult = Result<Value, ApiError>;
