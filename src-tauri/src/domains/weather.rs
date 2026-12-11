//! 天气领域：城市管理与天气缓存读取（对齐 旧版服务/weather.cjs）。
//! 在线取数依赖和风天气的 JWT/API Key 与 HTTP 客户端，尚未移植：
//! 有缓存时按「上次成功的数据」返回并在 error 里说明，无缓存则返回结构化错误。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

const KINDS: [&str; 7] = ["now", "hourly", "daily", "aqi", "indices", "alerts", "meta"];

fn city_view(row: &Value) -> Value {
    let is_home = row.get("isHome").and_then(|v| v.as_i64()).unwrap_or(0) == 1;
    json!({
        "id": row.get("id").cloned().unwrap_or(Value::Null),
        "name": row.get("name").cloned().unwrap_or(Value::Null),
        "home": is_home,
        "sort": row.get("sort").cloned().unwrap_or(Value::Null),
        "qweatherId": row.get("qweatherId").cloned().unwrap_or(Value::Null),
        "lat": row.get("lat").cloned().unwrap_or(Value::Null),
        "lon": row.get("lon").cloned().unwrap_or(Value::Null),
        "adm1": row.get("adm1").cloned().unwrap_or(Value::Null),
        "adm2": row.get("adm2").cloned().unwrap_or(Value::Null),
    })
}

fn city_row(conn: &Connection, id: &str) -> Result<Option<Value>, ApiError> {
    Ok(db::query_one(conn, "SELECT * FROM weather_city WHERE id = ?", &[db::arg(Some(id.into()))])?)
}

fn cities(conn: &Connection) -> Result<Value, ApiError> {
    let rows = db::query(
        conn,
        "SELECT * FROM weather_city ORDER BY is_home DESC, sort ASC, name ASC",
        &[],
    )?;
    Ok(Value::Array(rows.iter().map(city_view).collect()))
}

fn add_city(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::invalid("CITY_NAME_REQUIRED"));
    }
    db::with_tx(conn, |c| {
        let max = db::scalar_i64(c, "SELECT COALESCE(MAX(sort), -1) FROM weather_city", &[]).unwrap_or(-1);
        let id = db::uid("city");
        let qid = p.get("qweatherId").and_then(|v| v.as_str()).map(|s| s.to_string());
        let lat = p.get("lat").and_then(|v| v.as_f64());
        let lon = p.get("lon").and_then(|v| v.as_f64());
        let adm1 = p.get("adm1").and_then(|v| v.as_str()).map(|s| s.to_string());
        let adm2 = p.get("adm2").and_then(|v| v.as_str()).map(|s| s.to_string());
        db::exec(
            c,
            "INSERT INTO weather_city (id, name, is_home, sort, qweather_id, lat, lon, adm1, adm2, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
            &[
                db::arg(Some(id.clone())),
                db::arg(Some(name.clone())),
                db::argi(Some(0)),
                db::argi(Some(max + 1)),
                db::arg(qid),
                lat.map(Value::from).unwrap_or(Value::Null),
                lon.map(Value::from).unwrap_or(Value::Null),
                db::arg(adm1),
                db::arg(adm2),
                db::argi(Some(db::now_ms())),
            ],
        )?;
        match city_row(c, &id)? {
            Some(r) => Ok(city_view(&r)),
            None => Err(ApiError::not_found("city")),
        }
    })
}

fn remove_city(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    db::with_tx(conn, |c| {
        let row = city_row(c, &id)?.ok_or_else(|| ApiError::new("CITY_NOT_FOUND", "城市不存在"))?;
        if row.get("isHome").and_then(|v| v.as_i64()).unwrap_or(0) == 1 {
            return Err(ApiError::new("HOME_CITY_NO_DELETE", "主城不能删除"));
        }
        db::exec(c, "DELETE FROM weather_city WHERE id = ?", &[db::arg(Some(id.clone()))])?;
        Ok(json!(true))
    })
}

fn set_home(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    db::with_tx(conn, |c| {
        city_row(c, &id)?.ok_or_else(|| ApiError::new("CITY_NOT_FOUND", "城市不存在"))?;
        db::exec(c, "UPDATE weather_city SET is_home = 0", &[])?;
        db::exec(c, "UPDATE weather_city SET is_home = 1 WHERE id = ?", &[db::arg(Some(id.clone()))])?;
        match city_row(c, &id)? {
            Some(r) => Ok(city_view(&r)),
            None => Err(ApiError::not_found("city")),
        }
    })
}

/// 五类齐全才算命中；任一缺失或解析失败都视为未命中。
fn read_cache(conn: &Connection, city_id: &str) -> Result<Option<(Value, i64)>, ApiError> {
    let rows = db::query(
        conn,
        "SELECT kind, payload, fetched_at FROM weather_cache WHERE city_id = ?",
        &[db::arg(Some(city_id.into()))],
    )?;
    if rows.len() < KINDS.len() {
        return Ok(None);
    }
    let mut map = serde_json::Map::new();
    let mut fetched_at = 0i64;
    for r in rows {
        let kind = r.get("kind").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let payload = r.get("payload").and_then(|v| v.as_str()).unwrap_or("null");
        let parsed: Value = match serde_json::from_str(payload) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        map.insert(kind, parsed);
        fetched_at = fetched_at.max(r.get("fetchedAt").and_then(|v| v.as_i64()).unwrap_or(0));
    }
    for k in KINDS.iter() {
        if !map.contains_key(*k) {
            return Ok(None);
        }
    }
    Ok(Some((Value::Object(map), fetched_at)))
}

fn snapshot_view(city: &Value, data: &Value, fetched_at: i64, from_cache: bool, error: Option<String>) -> Value {
    let meta = data.get("meta").cloned().unwrap_or(Value::Null);
    json!({
        "cityId": city.get("id").cloned().unwrap_or(Value::Null),
        "name": city.get("name").cloned().unwrap_or(Value::Null),
        "fromCache": from_cache,
        "fetchedAt": if fetched_at > 0 { fetched_at } else { db::now_ms() },
        "now": data.get("now").cloned().unwrap_or(Value::Null),
        "hourly": data.get("hourly").cloned().unwrap_or_else(|| json!([])),
        "daily": data.get("daily").cloned().unwrap_or_else(|| json!([])),
        "aqi": data.get("aqi").cloned().unwrap_or_else(|| json!({"num":0,"level":"—","pm25":0,"pm10":0,"o3":0})),
        "indices": data.get("indices").cloned().unwrap_or_else(|| json!([])),
        "alerts": data.get("alerts").cloned().unwrap_or_else(|| json!([])),
        "source": meta.get("source").and_then(|v| v.as_str()).unwrap_or("qweather"),
        "updateTime": meta.get("updateTime").and_then(|v| v.as_str()).unwrap_or(""),
        "error": error,
    })
}

/// 写一份完整快照到天气缓存（7 类 kind 各一行）。
fn write_cache(conn: &Connection, city_id: &str, snapshot: &Value) -> Result<(), ApiError> {
    let at = db::now_ms();
    for kind in KINDS.iter() {
        let payload = snapshot.get(*kind).cloned().unwrap_or(Value::Null);
        db::exec(
            conn,
            "INSERT OR REPLACE INTO weather_cache (city_id, kind, payload, fetched_at) VALUES (?, ?, ?, ?)",
            &[
                db::arg(Some(city_id.to_string())),
                db::arg(Some((*kind).to_string())),
                db::arg(Some(payload.to_string())),
                db::argi(Some(at)),
            ],
        )?;
    }
    Ok(())
}

/// 读缓存：命中且未过期时直接给视图，省掉一次网络取数。
fn fresh_cache_view(
    conn: &Connection,
    city: &Value,
    city_id: &str,
    cache_min: i64,
) -> Result<Option<Value>, ApiError> {
    if let Some((data, fetched_at)) = read_cache(conn, city_id)? {
        if db::now_ms() - fetched_at < cache_min * 60_000 {
            return Ok(Some(snapshot_view(city, &data, fetched_at, true, None)));
        }
    }
    Ok(None)
}

/// 城市还没定位过时先走 GeoAPI：网络部分不碰库，返回定位结果供调用方写回。
fn ensure_location(
    cfg: &crate::qweather::Config,
    auth: &crate::qweather::Auth,
    city: &Value,
) -> Result<(Value, Option<Value>), ApiError> {
    let mut resolved = city.clone();
    let qid = resolved.get("qweatherId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if !qid.is_empty() {
        return Ok((resolved, None));
    }
    let name = resolved.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let geo = crate::qweather::lookup_city_with(cfg, auth, &name)?;
    resolved["qweatherId"] = geo.get("id").cloned().unwrap_or(Value::Null);
    resolved["lat"] = geo.get("lat").cloned().unwrap_or(Value::Null);
    resolved["lon"] = geo.get("lon").cloned().unwrap_or(Value::Null);
    Ok((resolved, Some(geo)))
}

fn write_geo(conn: &Connection, city_id: &str, geo: &Value) -> Result<(), ApiError> {
    db::exec(
        conn,
        "UPDATE weather_city SET qweather_id = ?, lat = ?, lon = ?, adm1 = ?, adm2 = ?, updated_at = ?, name = ? WHERE id = ?",
        &[
            db::arg(geo.get("id").and_then(|v| v.as_str()).map(|s| s.to_string())),
            geo.get("lat").map(|v| db::arg(Some(v.to_string()))).unwrap_or(db::arg(None)),
            geo.get("lon").map(|v| db::arg(Some(v.to_string()))).unwrap_or(db::arg(None)),
            db::arg(geo.get("adm1").and_then(|v| v.as_str()).map(|s| s.to_string())),
            db::arg(geo.get("adm2").and_then(|v| v.as_str()).map(|s| s.to_string())),
            db::argi(Some(db::now_ms())),
            db::arg(geo.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())),
            db::arg(Some(city_id.to_string())),
        ],
    )?;
    Ok(())
}

fn store_ok(
    app: Option<&tauri::AppHandle>,
    conn: &Connection,
    resolved: &Value,
    city_id: &str,
    mut data: Value,
) -> Result<Value, ApiError> {
    let fetched_at = db::now_ms();
    data["meta"] = json!({
        "source": "qweather",
        "updateTime": data.get("updateTime").cloned().unwrap_or_else(|| json!("")),
        "fetchedAt": fetched_at
    });
    write_cache(conn, city_id, &data)?;
    let view = snapshot_view(resolved, &data, fetched_at, false, None);
    // 新预警随这波取数一起推出去；同一条预警靠 id 去重，不会因为每 5 分钟刷新一次而重复提醒。
    push_alerts(app, conn, &view);
    Ok(view)
}

fn store_err(conn: &Connection, city: &Value, city_id: &str, err: ApiError) -> Result<Value, ApiError> {
    // 在线取数失败：有缓存就降级展示，并把原因带回去
    if let Some((data, at)) = read_cache(conn, city_id)? {
        return Ok(snapshot_view(city, &data, at, true, Some(err.message.clone())));
    }
    Err(err)
}

/// 锁内取数（保留给直接调 handle 的路径）。api.rs 把 weather.fetch 路由到 fetch_detached。
fn fetch(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let city_id = p.get("cityId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let force = p.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    let city = city_row(conn, &city_id)?.ok_or_else(|| ApiError::new("CITY_NOT_FOUND", "城市不存在"))?;

    let cfg = crate::qweather::config(conn);
    let auth = crate::qweather::credentials(conn);
    if !force {
        if let Some(view) = fresh_cache_view(conn, &city, &city_id, cfg.cache_min)? {
            return Ok(view);
        }
    }

    let (resolved, geo) = ensure_location(&cfg, &auth, &city)?;
    if let Some(geo) = geo.as_ref() {
        write_geo(conn, &city_id, geo)?;
    }
    match crate::qweather::fetch_weather_with(&cfg, &auth, &resolved) {
        Ok(data) => store_ok(None, conn, &resolved, &city_id, data),
        Err(err) => store_err(conn, &city, &city_id, err),
    }
}

/// 放掉库锁再联网的取数：和风一次要 3~5 秒，整段攥着全局 DB 锁时，
/// 所有 IPC（点菜单、加载列表）都堵在锁上，界面就像卡死。
pub fn fetch_detached(
    app: &tauri::AppHandle,
    state: &crate::AppState,
    p: &Value,
) -> Result<Value, ApiError> {
    let city_id = p.get("cityId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let force = p.get("force").and_then(|v| v.as_bool()).unwrap_or(false);

    // 阶段一：锁内只读城市、配置、缓存
    let (city, cfg, auth) = {
        let conn = state
            .conn
            .lock()
            .map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
        let city = city_row(&conn, &city_id)?
            .ok_or_else(|| ApiError::new("CITY_NOT_FOUND", "城市不存在"))?;
        let cfg = crate::qweather::config(&conn);
        let auth = crate::qweather::credentials(&conn);
        if !force {
            if let Some(view) = fresh_cache_view(&conn, &city, &city_id, cfg.cache_min)? {
                return Ok(view);
            }
        }
        (city, cfg, auth)
    };

    // 阶段二：不持锁联网
    let (resolved, geo) = ensure_location(&cfg, &auth, &city)?;
    let fetched = crate::qweather::fetch_weather_with(&cfg, &auth, &resolved);

    // 阶段三：锁内写回
    let conn = state
        .conn
        .lock()
        .map_err(|_| ApiError::new("DB_BUSY", "数据库连接被占用"))?;
    if let Some(geo) = geo.as_ref() {
        write_geo(&conn, &city_id, geo)?;
    }
    match fetched {
        Ok(data) => store_ok(Some(app), &conn, &resolved, &city_id, data),
        Err(err) => store_err(&conn, &city, &city_id, err),
    }
}

fn cache_status(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let city_id = p.get("cityId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let rows = db::query(
        conn,
        "SELECT kind, fetched_at FROM weather_cache WHERE city_id = ?",
        &[db::arg(Some(city_id.clone()))],
    )?;
    let mut kinds: Vec<String> = Vec::new();
    let mut fetched_at: Option<i64> = None;
    for r in rows {
        if let Some(k) = r.get("kind").and_then(|v| v.as_str()) {
            kinds.push(k.to_string());
        }
        let at = r.get("fetchedAt").and_then(|v| v.as_i64()).unwrap_or(0);
        fetched_at = Some(fetched_at.map_or(at, |v: i64| v.max(at)));
    }
    Ok(json!({
        "cityId": city_id,
        "cached": kinds.len() == KINDS.len(),
        "kinds": kinds,
        "fetchedAt": fetched_at,
    }))
}

/// 天气预警的去重窗口（小时）。预警从发布到解除常常跨一两天，用派生提醒那套
/// 12 小时口径会在第二天重复提醒同一条，按天级窗口判重更贴近实际。
const ALERT_DEDUPE_HOURS: i64 = 72;

/// 预警的落库/去重 id：接口给了 id 就用它，没给就用「城市 + 标题 + 发布时间」算稳定键，
/// 否则每次刷新都会算出一条新提醒。
fn alert_key(city_id: &str, alert: &Value) -> String {
    let raw_id = alert.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    if !raw_id.is_empty() {
        return format!("weather:alert:{}", raw_id);
    }
    let mut raw = String::from(city_id);
    for k in ["title", "type", "time"] {
        raw.push('|');
        raw.push_str(alert.get(k).and_then(|v| v.as_str()).unwrap_or(""));
    }
    // FNV-1a：不引依赖，只为把一段文本压成稳定短键
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in raw.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    format!("weather:alert:{:016x}", h)
}

/// 预警等级到推送强度：红色/橙色这类要提醒的走 strong（浮层更醒目、系统 toast 不静音）。
fn alert_level(alert: &Value) -> &'static str {
    let level = alert.get("level").and_then(|v| v.as_str()).unwrap_or("");
    let strong = level.contains('红')
        || level.contains('橙')
        || level.eq_ignore_ascii_case("severe")
        || level.eq_ignore_ascii_case("extreme");
    if strong {
        "strong"
    } else {
        "normal"
    }
}

/// 把快照里的预警逐条推进通知中心。
///
/// 只在 `store_ok`（真正取到新数据）里调用：断网降级走缓存时不推，频繁刷新也只会被去重挡掉。
/// 两道开关分别管「只关预警」(`weather.alertPush`) 与「整个天气模块」(`notify.weather`)，
/// 免打扰、隐私、系统 toast 等细节统一交给 `notify::push`。
fn push_alerts(app: Option<&tauri::AppHandle>, conn: &Connection, snap: &Value) {
    let Some(list) = snap.get("alerts").and_then(|v| v.as_array()) else {
        return;
    };
    if list.is_empty() {
        return;
    }
    let all = match crate::domains::settings::read_all(conn) {
        Ok(v) => v,
        Err(_) => return,
    };
    let weather = all.get("weather").cloned().unwrap_or_else(|| json!({}));
    if !weather.get("alertPush").and_then(|v| v.as_bool()).unwrap_or(true) {
        return;
    }
    let city = snap.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let city_id = snap.get("cityId").and_then(|v| v.as_str()).unwrap_or("");
    for a in list {
        let title = a.get("title").and_then(|v| v.as_str()).unwrap_or("天气预警");
        let mut body = String::new();
        if !city.is_empty() {
            body.push_str(city);
        }
        let level = a.get("level").and_then(|v| v.as_str()).unwrap_or("");
        if !level.is_empty() {
            if !body.is_empty() {
                body.push_str(" · ");
            }
            body.push_str(level);
        }
        let time = a.get("time").and_then(|v| v.as_str()).unwrap_or("");
        if !time.is_empty() {
            if !body.is_empty() {
                body.push_str(" · ");
            }
            body.push_str(time);
        }
        let text = a.get("text").and_then(|v| v.as_str()).unwrap_or("");
        if !text.is_empty() {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(text);
        }
        let dto = json!({
            "id": alert_key(city_id, a),
            "module": "weather",
            "level": alert_level(a),
            "title": title,
            "body": body,
            "dedupeHours": ALERT_DEDUPE_HOURS,
        });
        // 推送失败（例如库忙）不该让取数整体失败：预警只是附带产出
        let _ = crate::domains::notify::push(app, conn, &dto);
    }
}

/// 定时播报的时间点：每天 9 / 12 / 17 / 20 点各一次（整点后的第一次检查触发）。
pub const BROADCAST_HOURS: [i64; 4] = [9, 12, 17, 20];

fn local_hour(ts: i64, off: i64) -> (i64, i64) {
    let local = ts + off;
    let day = local.div_euclid(86_400_000);
    let hour = local.rem_euclid(86_400_000) / 3_600_000;
    (day, hour)
}

/// 播报里的温度/概率取整：接口给的是 24.0 / 24.3 这种浮点，念出来太机械（"24.0°C"）。
fn deg(v: Option<&Value>) -> String {
    match v {
        Some(Value::Number(n)) => {
            if let Some(f) = n.as_f64() {
                format!("{}", f.round() as i64)
            } else {
                "—".into()
            }
        }
        Some(other) => other.to_string(),
        None => "—".into(),
    }
}

/// 一条播报的正文：城市、实况、今日高低温、降水概率、风力。
fn broadcast_text(snap: &Value) -> String {
    let name = snap.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let now = snap.get("now").cloned().unwrap_or_else(|| json!({}));
    let today = snap
        .get("daily")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let temp = deg(now.get("temp"));
    let cond = now.get("cond").and_then(|v| v.as_str()).unwrap_or("—");
    let wind = now.get("wind").and_then(|v| v.as_str()).unwrap_or("");
    let hi = deg(today.get("hi"));
    let lo = deg(today.get("lo"));
    let pop = deg(today.get("pop"));
    let alerts = snap.get("alerts").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    let mut text = format!("{name} {cond} {temp}°C，今天 {lo}~{hi}°C，降水概率 {pop}%");
    if !wind.is_empty() {
        text.push_str("，");
        text.push_str(wind);
    }
    if alerts > 0 {
        text.push_str(&format!("；有 {alerts} 条天气预警"));
    }
    text
}

/// 定时播报：到点生成一条应用内通知（module=weather），同一小时只发一次。
/// 优先用缓存出稿（不因断网哑火），缓存缺失才真正请求一次天气接口。
pub fn broadcast_tick(
    app: &tauri::AppHandle,
    conn: &Connection,
) -> Result<Option<String>, ApiError> {
    broadcast_tick_inner(Some(app), conn, db::now_ms())
}

/// 与 broadcast_tick 相同，但用传入的毫秒时间（单元测试可注入 9:00）。
#[cfg(test)]
pub fn broadcast_tick_at(conn: &Connection, now: i64) -> Result<Option<String>, ApiError> {
    broadcast_tick_inner(None, conn, now)
}

fn broadcast_tick_inner(
    app: Option<&tauri::AppHandle>,
    conn: &Connection,
    now: i64,
) -> Result<Option<String>, ApiError> {
    let all = crate::domains::settings::read_all(conn)?;
    let weather = all.get("weather").cloned().unwrap_or_else(|| json!({}));
    let notify = all.get("notify").cloned().unwrap_or_else(|| json!({}));
    if !weather.get("broadcast").and_then(|v| v.as_bool()).unwrap_or(true) {
        return Ok(None);
    }
    if !notify.get("weather").and_then(|v| v.as_bool()).unwrap_or(true) {
        return Ok(None);
    }

    let off = db::scalar_i64(
        conn,
        "SELECT CAST((julianday('now','localtime') - julianday('now')) * 86400000 AS INTEGER)",
        &[],
    )
    .unwrap_or(0);
    let (day, hour) = local_hour(now, off);
    if !BROADCAST_HOURS.contains(&hour) {
        return Ok(None);
    }
    let marker = day * 100 + hour;
    let last = db::query_one(
        conn,
        "SELECT value FROM app_setting WHERE key = 'weatherBroadcastAt'",
        &[],
    )?;
    if let Some(row) = last {
        let raw = row.get("value").and_then(|v| v.as_str()).unwrap_or("0");
        if raw.trim().parse::<i64>().unwrap_or(0) == marker {
            return Ok(None);
        }
    }

    // 家庭城市优先；一个城市都没有时不发（不知道报哪里的天气）
    let Some(city) = db::query_one(
        conn,
        "SELECT * FROM weather_city ORDER BY is_home DESC, sort ASC, rowid ASC LIMIT 1",
        &[],
    )? else {
        return Ok(None);
    };
    let city_id = city.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if city_id.is_empty() {
        return Ok(None);
    }

    let snap = match read_cache(conn, &city_id)? {
        Some((data, at)) => snapshot_view(&city, &data, at, true, None),
        None => match fetch(conn, &json!({ "cityId": city_id })) {
            Ok(s) => s,
            // 没缓存又没配置凭据/断网：这一小时不发，避免推一条「—°C」的空播报
            Err(_) => return Ok(None),
        },
    };

    let title = format!("天气播报 · {:02}:00", hour);
    let body = broadcast_text(&snap);
    // 走推送引擎：通知中心落一行 + 按设置出应用内浮层 / 系统 toast
    crate::domains::notify::push(
        app,
        conn,
        &json!({ "module": "weather", "level": "normal", "title": title, "body": body }),
    )?;
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES ('weatherBroadcastAt', ?)",
        &[db::arg(Some(marker.to_string()))],
    )?;
    Ok(Some(body))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "cities" => cities(conn),
        "addCity" => add_city(conn, p),
        "removeCity" => remove_city(conn, p),
        "setHome" => set_home(conn, p),
        "fetch" => fetch(conn, p),
        "cache" => cache_status(conn, p),
        "searchCities" => {
            let keyword = p.get("keyword").and_then(|v| v.as_str()).unwrap_or("");
            crate::qweather::search_cities(conn, keyword)
        }
        // relocate：按经纬度找最近城市（前端定位用），走 GeoAPI 的城市搜索
        "relocate" => {
            let keyword = p
                .get("name")
                .or_else(|| p.get("keyword"))
                .and_then(|v| v.as_str())
                .unwrap_or("北京");
            crate::qweather::lookup_city(conn, keyword)
        }
        "test" => {
            let name = p.get("city").and_then(|v| v.as_str()).unwrap_or("北京");
            Ok(crate::qweather::test(conn, name))
        }
        other => Err(ApiError::not_migrated(&format!("weather:{}", other))),
    }
}

/// 缓存读写回归：临时目录建库，跑一遍「加城市 → 写 7 类快照 → 读回」。
/// 这条链路就是只读库时抛 `attempt to write a readonly database` 的那几条写语句
/// （`UPDATE weather_city` / `INSERT OR REPLACE INTO weather_cache`），
/// 不依赖 WebView 与网络，可在受限环境里直接 `cargo test` 验证。
#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (std::path::PathBuf, Connection) {
        // 沙箱里 %TEMP%（AppData）不可写，测试目录放到项目 target 下，随构建产物一起被忽略。
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("tk-weather-{}", db::uid("t")));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let (conn, _applied) = db::open(&dir.join("toolkit.db")).expect("开临时库");
        (dir, conn)
    }

    #[test]
    fn broadcast_fires_once_per_slot() {
        let (dir, conn) = temp_db();

        let city = add_city(&conn, &json!({ "name": "测试城" })).expect("加城市");
        let city_id = city.get("id").and_then(|v| v.as_str()).expect("城市 id").to_string();
        conn.execute("UPDATE weather_city SET is_home = 1 WHERE id = ?", rusqlite::params![city_id]).unwrap();
        write_cache(
            &conn,
            &city_id,
            &json!({
                "now": { "temp": 26, "cond": "晴", "wind": "东风 2 级" },
                "hourly": [],
                "daily": [{ "hi": 30, "lo": 20, "pop": 10 }],
                "aqi": { "num": 30, "level": "优" },
                "indices": [],
                "alerts": [],
                "meta": {}
            }),
        )
        .expect("写缓存");

        let off = db::scalar_i64(
            &conn,
            "SELECT CAST((julianday('now','localtime') - julianday('now')) * 86400000 AS INTEGER)",
            &[],
        )
        .unwrap_or(0);
        // 本地时间当天 09:00 对应的毫秒时间戳：第三方时区偏移也要算进去
        let local_day = (db::now_ms() + off).div_euclid(86_400_000);
        let nine = local_day * 86_400_000 + 9 * 3_600_000 - off;

        let text = broadcast_tick_at(&conn, nine).expect("播报应成功").expect("9 点要发一条");
        assert!(text.contains("测试城"), "正文带城市：{text}");
        assert!(text.contains("晴") && text.contains("26"), "正文带实况：{text}");
        assert!(broadcast_tick_at(&conn, nine + 60_000).unwrap().is_none(), "同一小时只发一次");
        assert!(broadcast_tick_at(&conn, nine + 3 * 3_600_000).unwrap().is_some(), "12 点再发一条");

        let rows = db::query(&conn, "SELECT module, title, body FROM notification ORDER BY created_at ASC", &[]).unwrap();
        assert_eq!(rows.len(), 2, "两条通知落库");
        assert_eq!(rows[0].get("module").and_then(|v| v.as_str()), Some("weather"));

        // 通知 › 天气 关掉后不再推送
        conn.execute(
            "INSERT OR REPLACE INTO app_setting (key,value) VALUES ('notify', ?)",
            rusqlite::params![json!({ "weather": false }).to_string()],
        )
        .unwrap();
        conn.execute("DELETE FROM app_setting WHERE key = 'weatherBroadcastAt'", []).unwrap();
        assert!(broadcast_tick_at(&conn, nine).unwrap().is_none(), "关掉开关后不推");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 预警推送：同一条预警反复刷新只推一次；关掉「天气 › 预警推送」后不再推。
    #[test]
    fn alerts_push_once_and_respect_switch() {
        let (dir, conn) = temp_db();

        let city = add_city(&conn, &json!({ "name": "测试城" })).expect("加城市");
        let city_id = city.get("id").and_then(|v| v.as_str()).expect("城市 id").to_string();
        let snap = snapshot_view(
            &city,
            &json!({
                "now": {}, "hourly": [], "daily": [], "aqi": {}, "indices": [],
                "alerts": [
                    { "id": "w1", "title": "暴雨橙色预警", "level": "橙色", "text": "未来3小时降雨量将达50毫米", "time": "2026-01-01T10:00+08:00" },
                    { "id": "w2", "title": "大风蓝色预警", "level": "蓝色", "text": "阵风7级", "time": "2026-01-01T11:00+08:00" }
                ],
                "meta": {}
            }),
            1,
            false,
            None,
        );

        push_alerts(None, &conn, &snap);
        let rows = db::query(&conn, "SELECT module, level, title FROM notification ORDER BY title ASC", &[]).unwrap();
        assert_eq!(rows.len(), 2, "两条预警各落一行：{:?}", rows);
        assert_eq!(rows.iter().filter(|r| r.get("module").and_then(|v| v.as_str()) == Some("weather")).count(), 2);
        let strong = rows
            .iter()
            .find(|r| r.get("title").and_then(|v| v.as_str()) == Some("暴雨橙色预警"))
            .expect("橙色预警那一行");
        assert_eq!(strong.get("level").and_then(|v| v.as_str()), Some("strong"), "橙色预警走 strong");

        // 同一份数据再取一次：去重挡住，不新增行
        push_alerts(None, &conn, &snap);
        let n = db::scalar_i64(&conn, "SELECT COUNT(*) FROM notification", &[]).unwrap_or(0);
        assert_eq!(n, 2, "同一条预警不重复推");

        // 关掉预警推送：新预警也不推
        conn.execute(
            "INSERT OR REPLACE INTO app_setting (key,value) VALUES ('weather', ?)",
            rusqlite::params![json!({ "alertPush": false }).to_string()],
        )
        .unwrap();
        let snap2 = snapshot_view(
            &city,
            &json!({
                "now": {}, "hourly": [], "daily": [], "aqi": {}, "indices": [],
                "alerts": [{ "id": "w3", "title": "高温黄色预警", "level": "黄色", "text": "37℃", "time": "2026-01-02T10:00+08:00" }],
                "meta": {}
            }),
            1,
            false,
            None,
        );
        push_alerts(None, &conn, &snap2);
        let n = db::scalar_i64(&conn, "SELECT COUNT(*) FROM notification", &[]).unwrap_or(0);
        assert_eq!(n, 2, "alertPush 关掉后不推");

        let _ = city_id;
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_write_then_read_round_trip() {
        let (dir, conn) = temp_db();

        let city = add_city(&conn, &json!({ "name": "测试城" })).expect("加城市");
        let city_id = city.get("id").and_then(|v| v.as_str()).expect("城市 id").to_string();
        assert!(read_cache(&conn, &city_id).unwrap().is_none(), "新城市不该有缓存");

        let mut snap = serde_json::Map::new();
        for kind in KINDS.iter() {
            snap.insert((*kind).to_string(), json!({ "kind": *kind, "v": 1 }));
        }
        write_cache(&conn, &city_id, &Value::Object(snap)).expect("写缓存");

        let (data, at) = read_cache(&conn, &city_id).unwrap().expect("7 类齐全应命中");
        assert!(at > 0, "fetched_at 应写入：{}", at);
        for kind in KINDS.iter() {
            assert_eq!(
                data.get(*kind).and_then(|v| v.get("kind")).and_then(|v| v.as_str()),
                Some(*kind),
                "{} 类应读回",
                kind
            );
        }

        // 二次写入走 INSERT OR REPLACE，不应因主键冲突失败
        write_cache(&conn, &city_id, &json!({ "now": { "kind": "now", "v": 2 } })).expect("覆盖写缓存");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
