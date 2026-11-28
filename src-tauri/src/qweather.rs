// 和风天气适配层（对齐 electron/services/qweather.cjs）：
// JWT(EdDSA) 或 API Key 认证 → GeoAPI 城市查询 → v7 天气 / 空气 / 指数 / 预警。
// 只做网络与字段映射，不写库。
use base64::Engine as _;
use ed25519_dalek::pkcs8::DecodePrivateKey;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db::{self, ApiError};
use crate::net;

const TIMEOUT_MS: u64 = 8000;
const LEGACY_HOSTS: [&str; 3] = ["api.qweather.com", "devapi.qweather.com", "geoapi.qweather.com"];

/// 缓存 token：与 Electron 一致的 15 分钟有效期
static TOKEN_CACHE: Mutex<(String, i64)> = Mutex::new((String::new(), 0));

fn now_sec() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub struct Config {
    pub host: String,
    pub geo_host: String,
    pub cache_min: i64,
    pub legacy_host: bool,
}

pub fn config(conn: &rusqlite::Connection) -> Config {
    let raw = net::setting_json(conn, "weather");
    let norm = |v: Option<&Value>| -> String {
        v.and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/')
            .to_string()
    };
    let host = norm(raw.get("host"));
    let geo_raw = norm(raw.get("geoHost"));
    let geo_host = if geo_raw.is_empty() { host.clone() } else { geo_raw };
    let cache_min = raw
        .get("refreshMin")
        .and_then(|v| v.as_i64())
        .or_else(|| raw.get("cacheMin").and_then(|v| v.as_i64()))
        .unwrap_or(5)
        .max(1);
    let legacy_host = !host.is_empty() && LEGACY_HOSTS.contains(&host.as_str());
    Config { host, geo_host, cache_min, legacy_host }
}

pub enum Auth {
    Jwt(String),
    Key(String),
    None,
}

fn read_jwt(conn: &rusqlite::Connection) -> Option<Value> {
    let raw = net::setting_raw(conn, "qweatherJwt")?;
    let plain = net::unpack_secret(&raw);
    let v: Value = serde_json::from_str(&plain).ok()?;
    if v.get("projectId").is_some() && v.get("keyId").is_some() && v.get("privateKey").is_some() {
        Some(v)
    } else {
        None
    }
}

fn make_token(cred: &Value) -> Result<String, ApiError> {
    let now = now_sec();
    if let Ok(cache) = TOKEN_CACHE.lock() {
        if !cache.0.is_empty() && cache.1 - 120 > now {
            return Ok(cache.0.clone());
        }
    }
    let key_id = cred.get("keyId").and_then(|v| v.as_str()).unwrap_or("");
    let dev_id = cred.get("developerId").and_then(|v| v.as_str()).unwrap_or("");
    let project_id = cred.get("projectId").and_then(|v| v.as_str()).unwrap_or("");
    let pem = cred.get("privateKey").and_then(|v| v.as_str()).unwrap_or("");
    if dev_id.is_empty() {
        return Err(ApiError::new("JWT_INCOMPLETE", "JWT 缺少开发者 ID（iss）"));
    }
    let signing_key = SigningKey::from_pkcs8_pem(pem).map_err(|_| {
        ApiError::new(
            "JWT_KEY_INVALID",
            "Ed25519 私钥无法解析，请粘贴完整的 PEM（-----BEGIN PRIVATE KEY----- 开头）",
        )
    })?;
    let header = json!({ "alg": "EdDSA", "kid": key_id });
    let exp = now + 900;
    let payload = json!({ "iss": dev_id, "sub": project_id, "iat": now - 30, "exp": exp });
    let input = format!("{}.{}", b64url(header.to_string().as_bytes()), b64url(payload.to_string().as_bytes()));
    let sig = signing_key.sign(input.as_bytes());
    let token = format!("{}.{}", input, b64url(&sig.to_bytes()));
    if let Ok(mut cache) = TOKEN_CACHE.lock() {
        cache.0 = token.clone();
        cache.1 = exp;
    }
    Ok(token)
}

pub fn credentials(conn: &rusqlite::Connection) -> Auth {
    if let Some(cred) = read_jwt(conn) {
        match make_token(&cred) {
            Ok(token) => return Auth::Jwt(token),
            Err(_) => return Auth::None,
        }
    }
    let key = net::setting_secret(conn, "weatherKey");
    if key.is_empty() {
        Auth::None
    } else {
        Auth::Key(key)
    }
}

fn code_message(code: &str) -> String {
    match code {
        "204" => "该地区暂无数据".into(),
        "400" => "请求参数错误".into(),
        "401" => "认证失败：API Key 无效或已过期".into(),
        "402" => "请求次数超限或余额不足".into(),
        "403" => "没有访问该接口的权限（请在控制台开通）".into(),
        "404" => "查询的地区不存在".into(),
        "429" => "请求过于频繁，已被限流".into(),
        "500" => "和风天气服务异常".into(),
        other => format!("和风天气返回错误码 {}", other),
    }
}

/// 统一 GET：JWT 走 Authorization: Bearer，API Key 走 query key。
fn get_json(conn: &rusqlite::Connection, host: &str, path: &str, params: &[(&str, String)]) -> Result<Value, ApiError> {
    let cfg = config(conn);
    let host = if host.is_empty() { cfg.host.as_str() } else { host };
    if host.is_empty() {
        return Err(ApiError::new(
            "HOST_REQUIRED",
            "请先在「设置 › 天气」填写控制台分配的 API Host（形如 abcxyz.re.qweatherapi.com）",
        ));
    }
    if LEGACY_HOSTS.contains(&host) {
        return Err(ApiError::new(
            "HOST_INVALID",
            &format!("和风天气已停用公共域名 {}，请改用控制台分配给你的 API Host", host),
        ));
    }
    let auth = credentials(conn);
    let mut pairs: Vec<(&str, String)> = params.to_vec();
    let mut headers: Vec<(&str, String)> = vec![("Accept", "application/json".into())];
    match &auth {
        Auth::Jwt(token) => headers.push(("Authorization", format!("Bearer {}", token))),
        Auth::Key(key) => pairs.push(("key", key.clone())),
        Auth::None => {
            return Err(ApiError::new(
                "NO_AUTH",
                "尚未配置和风天气身份认证（JWT 或 API Key）",
            ))
        }
    }
    let header_refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let url = format!("https://{}{}?{}", host, path, net::encode_query(&pairs));
    let resp = net::get(&url, &header_refs, TIMEOUT_MS)?;
    let text = resp.body.trim();
    if text.is_empty() {
        let hint = match resp.status {
            403 => "：API Host 未授权或不存在，请核对控制台里的 Host 与凭据是否属于同一项目",
            404 => "：路径或 location 不存在，请确认 API Host 正确",
            _ => "",
        };
        return Err(ApiError::new(
            &format!("HTTP_{}", resp.status),
            &format!("API 请求被拒绝（HTTP {}）{}", resp.status, hint),
        ));
    }
    let json: Value = serde_json::from_str(text)
        .map_err(|_| ApiError::new("BAD_JSON", "和风天气返回非 JSON 内容"))?;
    if let Some(err) = json.get("error") {
        let status = err.get("status").map(|v| v.to_string()).unwrap_or_default();
        let title = err.get("title").and_then(|v| v.as_str()).unwrap_or("和风天气请求失败");
        let detail = err.get("detail").and_then(|v| v.as_str()).unwrap_or("");
        return Err(ApiError::new(&status, &format!("{}：{}", title, detail)));
    }
    if let Some(code) = json.get("code").and_then(|v| v.as_str()) {
        if code != "200" {
            return Err(ApiError::new(code, &code_message(code)));
        }
    }
    if !(200..300).contains(&resp.status) && json.get("code").is_none() {
        return Err(ApiError::new(
            &format!("HTTP_{}", resp.status),
            &format!("和风天气请求失败（HTTP {}）", resp.status),
        ));
    }
    Ok(json)
}

pub fn search_cities(conn: &rusqlite::Connection, keyword: &str) -> Result<Value, ApiError> {
    let cfg = config(conn);
    let keyword = keyword.trim();
    if keyword.is_empty() {
        return Err(ApiError::new("CITY_NAME_REQUIRED", "请输入城市名称"));
    }
    let params = vec![
        ("location", keyword.to_string()),
        ("range", "cn".to_string()),
        ("number", "10".to_string()),
        ("lang", "zh".to_string()),
    ];
    let json = match get_json(conn, &cfg.geo_host, "/geo/v2/city/lookup", &params) {
        Ok(v) => v,
        Err(e) if e.code == "404" => return Ok(json!([])),
        Err(e) => return Err(e),
    };
    let list = json.get("location").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    Ok(Value::Array(
        list.iter()
            .map(|hit| {
                json!({
                    "qweatherId": hit.get("id").map(|v| v.to_string().trim_matches('"').to_string()).unwrap_or_default(),
                    "name": hit.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    "lat": hit.get("lat").and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
                    "lon": hit.get("lon").and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
                    "adm1": hit.get("adm1").cloned().unwrap_or(Value::Null),
                    "adm2": hit.get("adm2").cloned().unwrap_or(Value::Null)
                })
            })
            .collect(),
    ))
}

pub fn lookup_city(conn: &rusqlite::Connection, name: &str) -> Result<Value, ApiError> {
    let cfg = config(conn);
    let params = vec![
        ("location", name.trim().to_string()),
        ("range", "cn".to_string()),
        ("number", "5".to_string()),
        ("lang", "zh".to_string()),
    ];
    let json = get_json(conn, &cfg.geo_host, "/geo/v2/city/lookup", &params)?;
    let list = json.get("location").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let hit = list
        .first()
        .ok_or_else(|| ApiError::new("CITY_NOT_FOUND", &format!("未找到城市：{}", name)))?;
    Ok(json!({
        "id": hit.get("id").map(|v| v.to_string().trim_matches('"').to_string()).unwrap_or_default(),
        "name": hit.get("name").and_then(|v| v.as_str()).unwrap_or(name),
        "lat": hit.get("lat").and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
        "lon": hit.get("lon").and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
        "adm1": hit.get("adm1").cloned().unwrap_or(Value::Null),
        "adm2": hit.get("adm2").cloned().unwrap_or(Value::Null)
    }))
}

fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn sprite_of(code: &str, night: bool) -> &'static str {
    if code.is_empty() {
        return "partly";
    }
    match code {
        "100" | "150" => {
            if night {
                "moon"
            } else {
                "sun"
            }
        }
        "101" | "102" | "103" => "partly",
        "104" | "154" => "cloud",
        c if c.starts_with('3') => "rain",
        "302" | "303" => "thunder",
        c if c.starts_with('4') => "snow",
        c if c.starts_with('5') => "fog",
        _ => "partly",
    }
}

fn clock_of(iso: &str) -> String {
    match iso.find('T') {
        Some(i) if iso.len() >= i + 6 => iso[i + 1..i + 6].to_string(),
        _ => String::new(),
    }
}

fn day_label(iso: &str, index: usize) -> String {
    if index == 0 {
        return "今天".into();
    }
    if index == 1 {
        return "明天".into();
    }
    match days_from_civil_str(iso) {
        Some(days) => {
            // 1970-01-01 是周四
            let names = ["日", "一", "二", "三", "四", "五", "六"];
            let dow = ((days % 7) + 7 + 4) % 7;
            format!("周{}", names[dow as usize])
        }
        None => format!("第 {} 天", index + 1),
    }
}

pub fn fetch_weather_conn(conn: &rusqlite::Connection, city: &Value) -> Result<Value, ApiError> {
    let cfg = config(conn);
    let location = city
        .get("qweatherId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if location.is_empty() {
        return Err(ApiError::new(
            "CITY_UNRESOLVED",
            "该城市尚未通过 GeoAPI 定位，请在城市管理里重新定位",
        ));
    }
    let lat = city.get("lat").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let lon = city.get("lon").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let base = vec![("location", location.clone()), ("lang", "zh".to_string())];

    let now_json = get_json(conn, &cfg.host, "/v7/weather/now", &base)?;
    let safe = |path: &str, extra: Vec<(&str, String)>| -> Option<Value> {
        let mut params = base.clone();
        params.extend(extra);
        get_json(conn, &cfg.host, path, &params).ok()
    };
    let hourly_json = safe("/v7/weather/24h", vec![]);
    let daily_json = safe("/v7/weather/7d", vec![]);
    let air_json = safe("/v7/air/now", vec![]);
    let indices_json = safe("/v7/indices/1d", vec![("type", "0".to_string())]);
    let warn_json = safe("/v7/warning/now", vec![]);

    let daily = map_daily(daily_json.as_ref());
    let mut aqi = map_aqi(air_json.as_ref());
    if air_json.is_none() && lat != 0.0 && lon != 0.0 {
        let path = format!("/airquality/v1/current/{:.2}/{:.2}", lat, lon);
        if let Ok(v) = get_json(conn, &cfg.host, &path, &[("lang", "zh".to_string())]) {
            aqi = map_aqi_v1(&v);
        }
    }
    let mut alerts = map_alerts(warn_json.as_ref(), None);
    if alerts.is_empty() && lat != 0.0 && lon != 0.0 {
        let path = format!("/weatheralert/v1/current/{:.2}/{:.2}", lat, lon);
        if let Ok(v) = get_json(conn, &cfg.host, &path, &[("lang", "zh".to_string())]) {
            alerts = map_alerts(None, Some(&v));
        }
    }

    Ok(json!({
        "now": map_now(&now_json, &daily),
        "hourly": map_hourly(hourly_json.as_ref()),
        "daily": daily,
        "aqi": aqi,
        "indices": map_indices(indices_json.as_ref()),
        "alerts": alerts,
        "updateTime": text(now_json.get("updateTime")),
        "source": "qweather"
    }))
}

fn map_now(now_json: &Value, daily: &[Value]) -> Value {
    let n = now_json.get("now").cloned().unwrap_or_else(|| json!({}));
    let today = daily.first().cloned().unwrap_or_else(|| json!({}));
    let temp = num(n.get("temp"));
    json!({
        "temp": temp,
        "cond": if text(n.get("text")).is_empty() { "—".into() } else { text(n.get("text")) },
        "feel": n.get("feelsLike").map(|v| num(Some(v))).unwrap_or(temp),
        "humidity": num(n.get("humidity")),
        "wind": format!("{}{}", text(n.get("windDir")), if text(n.get("windScale")).is_empty() { String::new() } else { format!(" {} 级", text(n.get("windScale"))) }),
        "pressure": num(n.get("pressure")),
        "visibility": num(n.get("vis")),
        "uv": today.get("uvIndex").cloned().unwrap_or_else(|| json!("")),
        "sunrise": text(today.get("sunrise")),
        "sunset": text(today.get("sunset")),
        "obsTime": text(n.get("obsTime")),
        "precip": n.get("precip").map(|v| json!(num(Some(v)))).unwrap_or(Value::Null),
        "cloud": n.get("cloud").map(|v| json!(num(Some(v)))).unwrap_or(Value::Null)
    })
}

fn map_hourly(hourly_json: Option<&Value>) -> Value {
    let list = hourly_json
        .and_then(|v| v.get("hourly"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Value::Array(
        list.iter()
            .take(24)
            .map(|h| {
                let icon = text(h.get("icon"));
                json!({
                    "time": clock_of(&text(h.get("fxTime"))),
                    "icon": sprite_of(&icon, false),
                    "iconCode": icon,
                    "temp": num(h.get("temp")),
                    "pop": num(h.get("pop")),
                    "text": text(h.get("text")),
                    "wind": text(h.get("windDir")),
                    "windScale": text(h.get("windScale"))
                })
            })
            .collect(),
    )
}

fn map_daily(daily_json: Option<&Value>) -> Vec<Value> {
    let list = daily_json
        .and_then(|v| v.get("daily"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    list.iter()
        .take(7)
        .enumerate()
        .map(|(i, d)| {
            let date = text(d.get("fxDate"));
            let icon_day = text(d.get("iconDay"));
            json!({
                "dow": day_label(&date, i),
                "date": date,
                "icon": sprite_of(&icon_day, false),
                "iconNight": sprite_of(&text(d.get("iconNight")), true),
                "iconCode": icon_day,
                "hi": num(d.get("tempMax")),
                "lo": num(d.get("tempMin")),
                "pop": num(d.get("pop")),
                "textDay": text(d.get("textDay")),
                "textNight": text(d.get("textNight")),
                "sunrise": text(d.get("sunrise")),
                "sunset": text(d.get("sunset")),
                "uvIndex": d.get("uvIndex").cloned().unwrap_or(Value::Null),
                "windDirDay": text(d.get("windDirDay")),
                "windScaleDay": text(d.get("windScaleDay")),
                "moonPhase": text(d.get("moonPhase"))
            })
        })
        .collect()
}

fn map_aqi(air_json: Option<&Value>) -> Value {
    let a = air_json
        .and_then(|v| v.get("now"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let level = text(a.get("category"));
    let level = if level.is_empty() { "—".to_string() } else { level };
    let primary = text(a.get("primary"));
    let primary = if primary == "NA" { String::new() } else { primary };
    json!({
        "num": num(a.get("aqi")),
        "level": level,
        "pm25": num(a.get("pm2p5")),
        "pm10": num(a.get("pm10")),
        "o3": num(a.get("o3")),
        "no2": a.get("no2").map(|v| json!(num(Some(v)))).unwrap_or(Value::Null),
        "so2": a.get("so2").map(|v| json!(num(Some(v)))).unwrap_or(Value::Null),
        "co": a.get("co").map(|v| json!(num(Some(v)))).unwrap_or(Value::Null),
        "primary": primary
    })
}

fn map_aqi_v1(json_v: &Value) -> Value {
    let indexes = json_v.get("indexes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let idx = indexes
        .iter()
        .find(|x| x.get("code").and_then(|v| v.as_str()) == Some("us-epa"))
        .or_else(|| indexes.first())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let pollutants = json_v.get("pollutants").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let value_of = |code: &str| -> Option<f64> {
        pollutants
            .iter()
            .find(|p| p.get("code").and_then(|v| v.as_str()) == Some(code))
            .and_then(|p| p.get("concentration"))
            .and_then(|c| c.get("value"))
            .map(|v| num(Some(v)))
    };
    let level = text(idx.get("category"));
    let level = if level.is_empty() { "—".to_string() } else { level };
    json!({
        "num": num(idx.get("aqi")),
        "level": level,
        "pm25": value_of("pm2p5").unwrap_or(0.0),
        "pm10": value_of("pm10").unwrap_or(0.0),
        "o3": value_of("o3").unwrap_or(0.0),
        "no2": value_of("no2").map(Value::from).unwrap_or(Value::Null),
        "so2": value_of("so2").map(Value::from).unwrap_or(Value::Null),
        "co": value_of("co").map(Value::from).unwrap_or(Value::Null),
        "primary": idx.get("primaryPollutant").and_then(|p| p.get("name")).and_then(|v| v.as_str()).unwrap_or("")
    })
}

fn map_indices(indices_json: Option<&Value>) -> Value {
    let meta = |t: &str| -> Option<(&'static str, &'static str, i64)> {
        match t {
            "1" => Some(("运动", "sport", 3)),
            "2" => Some(("洗车", "car", 2)),
            "3" => Some(("穿衣", "clothes", 1)),
            "5" => Some(("紫外线", "uv", 5)),
            "13" => Some(("晾晒", "drop", 4)),
            _ => None,
        }
    };
    let list = indices_json
        .and_then(|v| v.get("daily"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut picked: Vec<(i64, Value)> = Vec::new();
    for it in &list {
        let t = text(it.get("type"));
        if let Some((name, icon, order)) = meta(&t) {
            let body = {
                let a = text(it.get("text"));
                if a.is_empty() { text(it.get("category")) } else { a }
            };
            picked.push((order, json!({ "name": name, "icon": icon, "text": body })));
        }
    }
    if picked.is_empty() {
        for (i, it) in list.iter().take(4).enumerate() {
            let name = {
                let n = text(it.get("name"));
                if n.is_empty() { "指数".to_string() } else { n }
            };
            picked.push((9 + i as i64, json!({ "name": name, "icon": "uv", "text": text(it.get("text")) })));
        }
    }
    picked.sort_by_key(|(o, _)| *o);
    Value::Array(picked.into_iter().take(4).map(|(_, v)| v).collect())
}

fn map_alerts(warn_json: Option<&Value>, fallback: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if let Some(list) = warn_json.and_then(|v| v.get("warning")).and_then(|v| v.as_array()) {
        for w in list {
            let title = {
                let t = text(w.get("title"));
                if t.is_empty() { text(w.get("type")) } else { t }
            };
            out.push(json!({
                "id": w.get("id").map(|v| v.to_string().trim_matches('"').to_string()).unwrap_or_default(),
                "title": if title.is_empty() { "天气预警".to_string() } else { title },
                "type": text(w.get("typeName")),
                "level": text(w.get("level")),
                "text": text(w.get("text")),
                "time": text(w.get("pubTime"))
            }));
        }
    }
    if let Some(list) = fallback.and_then(|v| v.get("alerts")).and_then(|v| v.as_array()) {
        for a in list {
            let ev = a
                .get("eventType")
                .and_then(|e| e.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("天气预警")
                .to_string();
            out.push(json!({
                "id": a.get("id").map(|v| v.to_string().trim_matches('"').to_string()).unwrap_or_default(),
                "title": ev,
                "type": ev,
                "level": text(a.get("severity")),
                "text": text(a.get("description")),
                "time": text(a.get("issuedTime"))
            }));
        }
    }
    out
}

/// 设置页自检：GeoAPI + 实时天气，验证 Host / 凭据 / 网络。
pub fn test(conn: &rusqlite::Connection, city_name: &str) -> Value {
    let cfg = config(conn);
    let base = json!({ "keySet": !net::setting_secret(conn, "weatherKey").is_empty(), "host": cfg.host, "geoHost": cfg.geo_host, "cacheMin": cfg.cache_min });
    let mut out = base;
    if cfg.host.is_empty() {
        out["ok"] = json!(false);
        out["code"] = json!("HOST_REQUIRED");
        out["message"] = json!("请填写控制台分配的 API Host（形如 abcxyz.re.qweatherapi.com）");
        return out;
    }
    if cfg.legacy_host {
        out["ok"] = json!(false);
        out["code"] = json!("HOST_INVALID");
        out["message"] = json!(format!("和风天气已停用公共域名 {}，请改用账号专属 API Host", cfg.host));
        return out;
    }
    let city = match lookup_city(conn, if city_name.is_empty() { "北京" } else { city_name }) {
        Ok(c) => c,
        Err(e) => {
            out["ok"] = json!(false);
            out["code"] = json!(e.code);
            out["message"] = json!(e.message);
            return out;
        }
    };
    let base_params = vec![
        ("location", text(city.get("id"))),
        ("lang", "zh".to_string()),
    ];
    match get_json(conn, &cfg.host, "/v7/weather/now", &base_params) {
        Ok(v) => {
            let n = v.get("now").cloned().unwrap_or_else(|| json!({}));
            out["ok"] = json!(true);
            out["city"] = json!(text(city.get("name")));
            out["message"] = json!(format!(
                "连接正常：{} 当前 {} {}°C（{}）",
                text(city.get("name")),
                text(n.get("text")),
                text(n.get("temp")),
                text(v.get("updateTime"))
            ));
        }
        Err(e) => {
            out["ok"] = json!(false);
            out["code"] = json!(e.code);
            out["message"] = json!(e.message);
        }
    }
    out
}

/// ISO 日期（2026-11-28 或 2026-11-28T08:00+08:00）→ 自 1970-01-01 起的天数。
fn days_from_civil_str(iso: &str) -> Option<i64> {
    let text = iso.trim();
    if text.len() < 10 {
        return None;
    }
    let y: i64 = text.get(0..4)?.parse().ok()?;
    let m: i64 = text.get(5..7)?.parse().ok()?;
    let d: i64 = text.get(8..10)?.parse().ok()?;
    Some(days_from_civil(y, m, d))
}

/// Howard Hinnant 的 days_from_civil（与 domains/project.rs 同一算法）。
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
