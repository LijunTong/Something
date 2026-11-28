//! 天气领域：城市管理与天气缓存读取（对齐 electron/services/weather.cjs）。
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

fn fetch(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let city_id = p.get("cityId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let city = city_row(conn, &city_id)?.ok_or_else(|| ApiError::new("CITY_NOT_FOUND", "城市不存在"))?;
    match read_cache(conn, &city_id)? {
        Some((data, fetched_at)) => Ok(snapshot_view(
            &city,
            &data,
            fetched_at,
            true,
            Some("Tauri 版暂未接入和风天气在线取数，展示上次缓存".into()),
        )),
        None => Err(ApiError::new(
            "WEATHER_OFFLINE",
            "Tauri 版暂未接入和风天气在线取数，且本地没有缓存",
        )),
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

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "cities" => cities(conn),
        "addCity" => add_city(conn, p),
        "removeCity" => remove_city(conn, p),
        "setHome" => set_home(conn, p),
        "fetch" => fetch(conn, p),
        "cache" => cache_status(conn, p),
        "searchCities" | "relocate" => Err(ApiError::new(
            "NOT_MIGRATED",
            &format!("weather:{} 需要和风天气在线接口，尚未迁移", method),
        )),
        other => Err(ApiError::not_migrated(&format!("weather:{}", other))),
    }
}
