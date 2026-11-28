//! 物流查询适配层：只做网络请求、签名与字段归一化（对齐 electron/services/parcelApi.cjs）。
//! 约束：不读设置、不写库，凭据由调用方解好传入；不做自动重试，失败以中文 ApiError 抛给上层。
//! 不新增依赖 —— md5 与 unpack_secret 都在本文件内自备。
use crate::db::{self, ApiError};
use base64::Engine as _;
use serde_json::{json, Value};
use std::time::Duration;

/// 与 Electron 版一致的请求超时（毫秒）
pub const TIMEOUT_MS: u64 = 8_000;
const USER_AGENT: &str = "Something-Parcel/1.0";

const KUAIDI100_URL: &str = "https://poll.kuaidi100.com/poll/query.do";
const KDNIAO_URL: &str = "https://api.kdniao.com/Ebusiness/EbusinessOrderHandle.aspx";
const JUHE_URL: &str = "https://v.juhe.cn/exp/index";

/// 状态优先级：刷新时只允许向前推进，不允许从「已签收」退回「在途」
pub fn status_rank(status: &str) -> i32 {
    match status {
        "派送中" => 1,
        "待取件" => 2,
        "已签收" => 3,
        _ => 0,
    }
}

/// 数据源是否已知（manual 也算已知，只是它不查任何接口）
pub fn is_known(provider: &str) -> bool {
    matches!(provider, "manual" | "kuaidi100" | "kdniao" | "juhe")
}

/// 数据源 → app_setting 里的凭据键（与 electron/services/settings.cjs 的 PARCEL_CRED_KEYS 一致）
pub fn credential_key(provider: &str) -> Option<&'static str> {
    match provider {
        "kuaidi100" => Some("parcelKey_kuaidi100"),
        "kdniao" => Some("parcelKey_kdniao"),
        "juhe" => Some("parcelKey_juhe"),
        _ => None,
    }
}

/// 凭据解包：新版是 `{"plain":"..."}`，旧版可能是 JSON 字符串或裸明文。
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

/// 一次查询的入参：credential 是已解包并解析成对象的 JSON，键名同各数据源面板字段。
pub struct QueryInput {
    pub provider: String,
    pub no: String,
    /// 当前数据源下的快递公司编码；识别不出时为空串，由接口层给中文提示
    pub code: String,
    /// 收件人手机号后四位（顺丰等快递需要）
    pub phone: String,
    pub credential: Value,
    /// 本机相对 UTC 的偏移（分钟）：接口时间串按本地时间解释，与 JS `new Date(y,m,d,…)` 同口径
    pub tz_offset_min: i64,
}

/// 统一入口：归一化成 { provider, state, status, pickupCode, station, traces }
pub fn query(input: &QueryInput) -> Result<Value, ApiError> {
    let no = input.no.trim();
    if no.is_empty() {
        return Err(ApiError::new("TRACKING_NOT_FOUND", "缺少快递单号"));
    }
    match input.provider.as_str() {
        "kuaidi100" => query_kuaidi100(input, no),
        "kdniao" => query_kdniao(input, no),
        "juhe" => query_juhe(input, no),
        "manual" => Err(ApiError::new(
            "PARCEL_NO_PROVIDER",
            "当前是手动维护模式，没有可调用的物流接口",
        )),
        other => Err(ApiError::new(
            "PROVIDER_ERROR",
            format!("未知的物流数据源：{}", if other.is_empty() { "空" } else { other }),
        )),
    }
}
/* ---------- HTTP ---------- */

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(TIMEOUT_MS))
        .build()
}

/// 发请求取回文本；HTTP 非 2xx 按 Electron 版口径报 PROVIDER_ERROR。
fn http_text(res: Result<ureq::Response, ureq::Error>) -> Result<String, ApiError> {
    match res {
        Ok(resp) => Ok(resp.into_string().unwrap_or_default()),
        Err(ureq::Error::Status(code, _)) => Err(ApiError::new(
            "PROVIDER_ERROR",
            format!("接口返回 HTTP {}", code),
        )),
        Err(e) => {
            let detail = e.to_string();
            let lower = detail.to_lowercase();
            if lower.contains("timed out") || lower.contains("timeout") {
                Err(ApiError::new(
                    "TIMEOUT",
                    format!("接口请求超时（{} 秒）", TIMEOUT_MS / 1000),
                ))
            } else {
                Err(ApiError::new("NETWORK", format!("网络请求失败：{}", detail)))
            }
        }
    }
}

fn parse_json(text: &str) -> Result<Value, ApiError> {
    serde_json::from_str::<Value>(text.trim())
        .map_err(|_| ApiError::new("PROVIDER_ERROR", "接口返回的不是 JSON"))
}

fn post_form(url: &str, pairs: &[(&str, &str)]) -> Result<Value, ApiError> {
    let body = form_encode(pairs);
    let res = agent()
        .post(url)
        .set("user-agent", USER_AGENT)
        .set("content-type", "application/x-www-form-urlencoded;charset=utf-8")
        .send_string(&body);
    parse_json(&http_text(res)?)
}

fn get_json(url: &str) -> Result<Value, ApiError> {
    let res = agent().get(url).set("user-agent", USER_AGENT).call();
    parse_json(&http_text(res)?)
}

/// application/x-www-form-urlencoded 序列化（与 JS URLSearchParams 逐字节一致）
fn form_encode(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (k, v) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(&form_escape(k));
        out.push('=');
        out.push_str(&form_escape(v));
    }
    out
}

fn form_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'*' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 接口给的报文归类成错误码（与 Electron 版 classifyMessage 同词表）
fn classify_message(text: &str) -> &'static str {
    let t = text.to_lowercase();
    if contains_any(
        &t,
        &[
            "签名", "授权", "appkey", "customer", "用户不存在", "未开通", "权限", "认证", "key",
        ],
    ) {
        return "AUTH";
    }
    if contains_any(&t, &["余额", "次数", "额度", "超过", "限制", "quota"]) {
        return "QUOTA";
    }
    if contains_any(
        &t,
        &[
            "无结果",
            "无轨迹",
            "不存在",
            "找不到",
            "暂无",
            "没有查到",
            "单号错误",
            "查无",
        ],
    ) {
        return "TRACKING_NOT_FOUND";
    }
    "PROVIDER_ERROR"
}

/// 接口返回的失败原因：等价于 JS 的 `String(a || b || fallback)`
fn reason_of(v: &Value, keys: &[&str], fallback: &str) -> String {
    let text = first_text(v, keys);
    if text.is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

/// 按词表归类后抛错（错误信息保留接口原文）
fn fail(reason: String) -> ApiError {
    ApiError::new(classify_message(&reason), reason)
}

/* ---------- 快递100：POST poll.kuaidi100.com/poll/query.do，sign = MD5(param+key+customer) 大写 ---------- */

fn query_kuaidi100(input: &QueryInput, no: &str) -> Result<Value, ApiError> {
    let customer = text_field(&input.credential, "customer");
    let key = text_field(&input.credential, "key");
    if customer.is_empty() || key.is_empty() {
        return Err(ApiError::new(
            "AUTH",
            "还没填写快递100 的 Customer 编码与授权 Key",
        ));
    }
    let code = input.code.trim();
    if code.is_empty() {
        return Err(ApiError::new(
            "COURIER_UNKNOWN",
            "快递100 需要快递公司编码，请在包裹上选择快递公司",
        ));
    }
    let param = json!({
        "com": code,
        "num": no,
        "phone": input.phone.trim(),
        "resultv2": "4"
    })
    .to_string();
    let sign = md5_hex(&format!("{}{}{}", param, key, customer)).to_uppercase();
    let raw = post_form(
        KUAIDI100_URL,
        &[("customer", &customer), ("sign", &sign), ("param", &param)],
    )?;
    map_kuaidi100(&raw, input.tz_offset_min)
}

fn map_kuaidi100(raw: &Value, tz: i64) -> Result<Value, ApiError> {
    let state = scalar_text(raw.get("status"));
    let failed = matches!(raw.get("result"), Some(Value::Bool(false)))
        || (!state.is_empty() && state != "200");
    if failed {
        let reason = reason_of(raw, &["message", "reason"], "快递100 返回查询失败");
        return Err(fail(reason));
    }
    let traces = collect_traces(raw.get("data"), tz, |item| {
        (
            first_text(item, &["ftime", "time"]),
            scalar_text(item.get("context")),
            scalar_text(item.get("location")),
        )
    });
    let signed = scalar_text(raw.get("ischeck")) == "1" || state == "3";
    Ok(finish("kuaidi100", &state, traces, signed))
}

/* ---------- 快递鸟：POST api.kdniao.com，DataSign = base64(MD5(RequestData+AppKey)) ---------- */

fn query_kdniao(input: &QueryInput, no: &str) -> Result<Value, ApiError> {
    let ebusiness_id = text_field(&input.credential, "ebusinessId");
    let app_key = text_field(&input.credential, "appKey");
    if ebusiness_id.is_empty() || app_key.is_empty() {
        return Err(ApiError::new("AUTH", "还没填写快递鸟的 EBusinessID 与 AppKey"));
    }
    let code = input.code.trim();
    if code.is_empty() {
        return Err(ApiError::new(
            "COURIER_UNKNOWN",
            "快递鸟需要快递公司编码，请在包裹上选择快递公司",
        ));
    }
    let request_data = json!({
        "OrderCode": "",
        "ShipperCode": code,
        "LogisticCode": no,
        "CustomerName": input.phone.trim()
    })
    .to_string();
    // 注意：签名用的是 md5 的十六进制**字符串**再做 base64，不是 md5 的原始 16 字节
    let data_sign =
        base64::engine::general_purpose::STANDARD.encode(md5_hex(&format!("{}{}", request_data, app_key)));
    let raw = post_form(
        KDNIAO_URL,
        &[
            ("RequestData", &request_data),
            ("EBusinessID", &ebusiness_id),
            ("RequestType", "1002"),
            ("DataSign", &data_sign),
            ("DataType", "2"),
        ],
    )?;
    map_kdniao(&raw, input.tz_offset_min)
}

fn map_kdniao(raw: &Value, tz: i64) -> Result<Value, ApiError> {
    if !matches!(raw.get("Success"), Some(Value::Bool(true))) {
        let reason = reason_of(raw, &["Reason"], "快递鸟返回查询失败");
        return Err(fail(reason));
    }
    let state = scalar_text(raw.get("State"));
    let traces = collect_traces(raw.get("Traces"), tz, |item| {
        (
            scalar_text(item.get("AcceptTime")),
            scalar_text(item.get("AcceptStation")),
            scalar_text(item.get("Location")),
        )
    });
    Ok(finish("kdniao", &state, traces, state == "3"))
}

/* ---------- 聚合数据：GET v.juhe.cn/exp/index ---------- */

fn query_juhe(input: &QueryInput, no: &str) -> Result<Value, ApiError> {
    let key = text_field(&input.credential, "key");
    if key.is_empty() {
        return Err(ApiError::new("AUTH", "还没填写聚合数据的 API Key"));
    }
    let code = input.code.trim();
    if code.is_empty() {
        return Err(ApiError::new(
            "COURIER_UNKNOWN",
            "聚合数据需要快递公司编码，请在包裹上选择快递公司",
        ));
    }
    let url = format!(
        "{}?{}",
        JUHE_URL,
        form_encode(&[("key", &key), ("com", code), ("no", no)])
    );
    let raw = get_json(&url)?;
    map_juhe(&raw, input.tz_offset_min)
}

fn map_juhe(raw: &Value, tz: i64) -> Result<Value, ApiError> {
    if scalar_text(raw.get("resultcode")) != "200" {
        let reason = reason_of(raw, &["reason"], "聚合数据返回查询失败");
        return Err(fail(reason));
    }
    let result = raw.get("result").cloned().unwrap_or_else(|| json!({}));
    let traces = collect_traces(result.get("list"), tz, |item| {
        (
            scalar_text(item.get("datetime")),
            scalar_text(item.get("remark")),
            scalar_text(item.get("zone")),
        )
    });
    let state = scalar_text(result.get("status"));
    let signed = state == "3" || state == "4";
    Ok(finish("juhe", &state, traces, signed))
}
/* ---------- 极简 MD5（不引 crate，够给快递100 / 快递鸟签名） ---------- */

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

fn md5_hex(text: &str) -> String {
    let mut out = String::with_capacity(32);
    for b in md5_digest(text.as_bytes()) {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn md5_digest(data: &[u8]) -> [u8; 16] {
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) = (
        0x67452301u32,
        0xefcdab89u32,
        0x98badcfeu32,
        0x10325476u32,
    );

    for chunk in msg.chunks(64) {
        let mut m = [0u32; 16];
        for (i, slot) in m.iter_mut().enumerate() {
            let p = i * 4;
            *slot = u32::from_le_bytes([chunk[p], chunk[p + 1], chunk[p + 2], chunk[p + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            let tmp = d;
            d = c;
            c = b;
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/* ---------- 取值 / 字符串小工具 ---------- */

/// 标量转文本：字符串原样，数字与布尔取 JSON 文本，null / 缺失为空串
fn scalar_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// 依次取第一个非空字段（等价 JS 的 `a || b`）
fn first_text(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        let text = scalar_text(v.get(*k));
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

/// 凭据字段：`String(cred.key || '').trim()`
fn text_field(credential: &Value, key: &str) -> String {
    first_text(credential, &[key]).trim().to_string()
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| text.contains(n))
}

/// 把接口的轨迹数组映射成 { nodeTime, description, location }，丢掉空描述
fn collect_traces<F>(list: Option<&Value>, tz_offset_min: i64, pick: F) -> Vec<Value>
where
    F: Fn(&Value) -> (String, String, String),
{
    let mut out = Vec::new();
    if let Some(Value::Array(items)) = list {
        for item in items {
            let (time_text, description, location) = pick(item);
            let description = description.trim().to_string();
            if description.is_empty() {
                continue;
            }
            let location = location.trim().to_string();
            out.push(json!({
                "nodeTime": parse_time(&time_text, tz_offset_min),
                "description": description,
                "location": if location.is_empty() { Value::Null } else { Value::String(location) },
            }));
        }
    }
    out
}

/* ---------- 归一化：状态 / 取件码 / 取件点 ---------- */

const SIGNED_HINTS: &[&str] = &["签收", "已妥投", "投递成功", "已代收"];
const DELIVERING_HINTS: &[&str] = &["派件", "派送", "正在投递"];
const PICKUP_HINTS: &[&str] = &[
    "取件码", "提货码", "待取件", "请取件", "已到驿站", "快递柜", "智能柜", "丰巢", "菜鸟驿站",
    "便利店", "自提",
];
const STATION_SUFFIXES: &[&str] = &[
    "驿站", "快递柜", "智能柜", "自提点", "服务点", "代收点", "便利店",
];

fn description_of(trace: &Value) -> String {
    scalar_text(trace.get("description"))
}

/// 以「最新一条轨迹 + 接口状态码」判定，历史节点只用来找取件码 / 取件点
fn normalize_status(state: &str, traces: &[Value], signed: bool) -> String {
    let latest = traces.first().map(description_of).unwrap_or_default();
    if signed || state == "3" {
        return "已签收".to_string();
    }
    if contains_any(&latest, SIGNED_HINTS) {
        return "已签收".to_string();
    }
    if state == "5" || delivering(&latest) {
        return "派送中".to_string();
    }
    if contains_any(&latest, PICKUP_HINTS) {
        return "待取件".to_string();
    }
    for trace in traces {
        if contains_any(&description_of(trace), PICKUP_HINTS) {
            return "待取件".to_string();
        }
    }
    "在途".to_string()
}

fn delivering(text: &str) -> bool {
    if contains_any(text, DELIVERING_HINTS) {
        return true;
    }
    // 对应 /快递员.*(取件|派送)/：同一行内「快递员」之后出现取件或派送（JS 的 . 不跨行）
    match text.find("快递员") {
        Some(i) => {
            let tail = &text[i + "快递员".len()..];
            let line = tail.split('\n').next().unwrap_or("");
            contains_any(line, &["取件", "派送"])
        }
        None => false,
    }
}

fn pickup_code(traces: &[Value]) -> Option<String> {
    for trace in traces {
        if let Some(code) = scan_pickup_code(&description_of(trace)) {
            return Some(code);
        }
    }
    None
}

/// 等价于 /[取提][件货]码[：:\s]*([A-Za-z0-9-]{3,12})/，返回第一个命中
fn scan_pickup_code(text: &str) -> Option<String> {
    const MARKERS: &[&str] = &["取件码", "取货码", "提件码", "提货码"];
    let mut from = 0usize;
    while from < text.len() {
        let mut hit: Option<(usize, usize)> = None;
        for marker in MARKERS {
            if let Some(rel) = text[from..].find(marker) {
                let idx = from + rel;
                if hit.map_or(true, |(best, _)| idx < best) {
                    hit = Some((idx, marker.len()));
                }
            }
        }
        let (idx, marker_len) = match hit {
            Some(v) => v,
            None => return None,
        };
        let mut cursor = idx + marker_len;
        while cursor < text.len() {
            let ch = match text[cursor..].chars().next() {
                Some(c) => c,
                None => break,
            };
            if ch == '：' || ch == ':' || ch.is_whitespace() {
                cursor += ch.len_utf8();
            } else {
                break;
            }
        }
        let mut code = String::new();
        for ch in text[cursor..].chars() {
            if code.len() >= 12 || !(ch.is_ascii_alphanumeric() || ch == '-') {
                break;
            }
            code.push(ch);
        }
        if code.len() >= 3 {
            return Some(code);
        }
        from = idx + marker_len;
    }
    None
}

fn pick_station(traces: &[Value]) -> Option<String> {
    for trace in traces {
        let text = format!(
            "{} {}",
            description_of(trace),
            scalar_text(trace.get("location"))
        );
        if let Some(name) = scan_station(&text) {
            return Some(strip_station_prefix(&name));
        }
    }
    None
}

/// 等价于 STATION_RE：起点升序，前缀长度 2~20 且贪婪降序（与 JS 回溯顺序一致）
fn scan_station(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let suffixes: Vec<Vec<char>> = STATION_SUFFIXES
        .iter()
        .map(|s| s.chars().collect())
        .collect();
    for start in 0..chars.len() {
        let mut run = 0usize;
        while start + run < chars.len() && run < 20 && is_station_char(chars[start + run]) {
            run += 1;
        }
        let mut k = run;
        while k >= 2 {
            for suffix in &suffixes {
                let end = start + k + suffix.len();
                if end <= chars.len() && chars[start + k..end] == suffix[..] {
                    return Some(chars[start..end].iter().collect());
                }
            }
            k -= 1;
        }
    }
    None
}

fn is_station_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(ch, '·' | '-' | '(' | ')' | '（' | '）')
        || ('\u{4e00}'..='\u{9fa5}').contains(&ch)
}

/// 对应 `.replace(/^.*?(到达|存放于|已放至|放在|已到)/, '')`：按 JS 的最左最短匹配剥前缀
fn strip_station_prefix(name: &str) -> String {
    const VERBS: &[&str] = &["到达", "存放于", "已放至", "放在", "已到"];
    let mut best_end: Option<usize> = None;
    for verb in VERBS {
        if let Some(idx) = name.find(verb) {
            let end = idx + verb.len();
            if best_end.map_or(true, |b| end < b) {
                best_end = Some(end);
            }
        }
    }
    match best_end {
        Some(end) => name[end..].to_string(),
        None => name.to_string(),
    }
}

fn finish(provider: &str, state: &str, mut traces: Vec<Value>, signed: bool) -> Value {
    traces.sort_by(|a, b| {
        let ta = a.get("nodeTime").and_then(|v| v.as_i64()).unwrap_or(0);
        let tb = b.get("nodeTime").and_then(|v| v.as_i64()).unwrap_or(0);
        tb.cmp(&ta)
    });
    let status = normalize_status(state, &traces, signed);
    json!({
        "provider": provider,
        "state": state,
        "status": status,
        "pickupCode": pickup_code(&traces),
        "station": pick_station(&traces),
        "traces": traces,
    })
}

/* ---------- 时间 ---------- */

/// 接口时间串统一按本地时间解析：2024-05-01 10:20:30 / 2024-05-01T10:20:30
fn parse_time(value: &str, tz_offset_min: i64) -> i64 {
    let text = value.trim();
    if text.is_empty() {
        return db::now_ms();
    }
    match parse_datetime(text) {
        Some((y, mo, d, h, mi, s)) => local_ms(y, mo, d, h, mi, s, tz_offset_min),
        None => db::now_ms(),
    }
}

fn parse_datetime(text: &str) -> Option<(i64, i64, i64, i64, i64, i64)> {
    let b = text.as_bytes();
    let year = digits(b, 0, 4)?;
    let sep = *b.get(4)?;
    if sep != b'-' && sep != b'/' {
        return None;
    }
    let month = digits(b, 5, 2)?;
    if *b.get(7)? != sep {
        return None;
    }
    let day = digits(b, 8, 2)?;
    let gap = *b.get(10)?;
    if gap != b' ' && gap != b'T' && gap != b'/' {
        return None;
    }
    let hour = digits(b, 11, 2)?;
    if *b.get(13)? != b':' {
        return None;
    }
    let minute = digits(b, 14, 2)?;
    if b.len() >= 19 {
        if b[16] != b':' {
            return None;
        }
        let second = digits(b, 17, 2)?;
        return Some((year, month, day, hour, minute, second));
    }
    Some((year, month, day, hour, minute, 0))
}

fn digits(b: &[u8], from: usize, count: usize) -> Option<i64> {
    if from + count > b.len() {
        return None;
    }
    let mut value: i64 = 0;
    for i in from..from + count {
        if !b[i].is_ascii_digit() {
            return None;
        }
        value = value * 10 + (b[i] - b'0') as i64;
    }
    Some(value)
}

/// 本地墙上时间 → 毫秒时间戳（JS `new Date(y,m-1,d,h,mi,s).getTime()` 同口径）
fn local_ms(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64, tz_offset_min: i64) -> i64 {
    let secs = days_from_civil(y, mo, d) * 86_400 + h * 3_600 + mi * 60 + s;
    secs * 1_000 - tz_offset_min * 60_000
}

/// Howard Hinnant 的 days_from_civil（1970-01-01 为 0）
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
