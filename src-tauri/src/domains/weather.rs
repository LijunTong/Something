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

fn fetch(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let city_id = p.get("cityId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let force = p.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    let city = city_row(conn, &city_id)?.ok_or_else(|| ApiError::new("CITY_NOT_FOUND", "城市不存在"))?;

    let cfg = crate::qweather::config(conn);
    if !force {
        if let Some((_, fetched_at)) = read_cache(conn, &city_id)? {
            let ttl = cfg.cache_min * 60_000;
            if db::now_ms() - fetched_at < ttl {
                let (data, at) = read_cache(conn, &city_id)?.unwrap();
                return Ok(snapshot_view(&city, &data, at, true, None));
            }
        }
    }

    // 城市还没定位过：先走 GeoAPI 拿 LocationID 与经纬度并回写
    let mut resolved = city.clone();
    let qid = resolved.get("qweatherId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if qid.is_empty() {
        let name = resolved.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let geo = crate::qweather::lookup_city(conn, &name)?;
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
                db::arg(Some(city_id.clone())),
            ],
        )?;
        resolved["qweatherId"] = geo.get("id").cloned().unwrap_or(Value::Null);
        resolved["lat"] = geo.get("lat").cloned().unwrap_or(Value::Null);
        resolved["lon"] = geo.get("lon").cloned().unwrap_or(Value::Null);
    }

    match crate::qweather::fetch_weather_conn(conn, &resolved) {
        Ok(mut data) => {
            let fetched_at = db::now_ms();
            data["meta"] = json!({
                "source": "qweather",
                "updateTime": data.get("updateTime").cloned().unwrap_or_else(|| json!("")),
                "fetchedAt": fetched_at
            });
            write_cache(conn, &city_id, &data)?;
            Ok(snapshot_view(&resolved, &data, fetched_at, false, None))
        }
        Err(err) => {
            // 在线取数失败：有缓存就降级展示，并把原因带回去
            if let Some((data, at)) = read_cache(conn, &city_id)? {
                return Ok(snapshot_view(&city, &data, at, true, Some(err.message.clone())));
            }
            Err(err)
        }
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
        let dir = std::env::temp_dir().join(format!("tk-weather-{}", db::uid("t")));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let (conn, _applied) = db::open(&dir.join("toolkit.db")).expect("开临时库");
        (dir, conn)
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
