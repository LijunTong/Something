//! 天气数据源凭据：API Key / JWT 的读写、明文按需回显与连通性自检。
//!
//! 对齐 electron/services/settings.cjs 里的天气凭据部分（readWeatherKey / readJwtCred /
//! weatherAuthMode / readJwtMeta / readApiKeyHint / setWeatherKey / setWeatherJwt /
//! clearWeatherJwt / revealSecret / testWeather）。单独成文件是因为这五个方法只碰
//! app_setting 的两行凭据，跟 settings 的「配置读写」不是一类事。
//!
//! 落库格式与 Electron 的 secret.pack 一致：值是 `{"plain":"..."}` 这层 JSON 字符串，
//! 内层才是明文（JWT 的明文本身又是一个 JSON 对象）。这里不另发明格式，否则两版来回
//! 切换时凭据会互相读不出来。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

/// API Key 的 app_setting 键（明文，{"plain":...} 包装）
const KEY_SETTING: &str = "weatherKey";
/// JWT 四项的 app_setting 键（明文是 {developerId,projectId,keyId,privateKey} 的 JSON）
const JWT_SETTING: &str = "qweatherJwt";

/// 分派层在进 settings 域之前先用它判断：这五个方法归本文件处理。
pub fn is_weather_method(method: &str) -> bool {
    matches!(
        method,
        "setWeatherKey" | "setWeatherJwt" | "clearWeatherJwt" | "revealSecret" | "testWeather"
    )
}

/// 读一行 app_setting 的原始值（不存在返回 None）。原始值可能还是旧版密文，
/// 所以这里只负责取字符串，解包统一交给 net::unpack_secret。
/// 不复用 net::setting_raw：那个版本把 DB 错误吞成 None，凭据读失败会被误判成「没配置」，
/// 这里要把错误抛给上层，设置页才知道是库出问题而不是用户没填。
fn raw_setting(conn: &Connection, key: &str) -> Result<Option<String>, ApiError> {
    let row = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[json!(key)])?;
    Ok(row.and_then(|r| r.get("value").and_then(|v| v.as_str()).map(|s| s.to_string())))
}

/// 写一行凭据：值按 Electron 的 secret.pack 包成 {"plain":...}，不写明文裸串。
fn put_secret(conn: &Connection, key: &str, plain: &str) -> Result<(), ApiError> {
    let packed = json!({ "plain": plain }).to_string();
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)",
        &[json!(key), json!(packed)],
    )?;
    Ok(())
}

fn delete_setting(conn: &Connection, key: &str) -> Result<(), ApiError> {
    db::exec(conn, "DELETE FROM app_setting WHERE key = ?", &[json!(key)])?;
    Ok(())
}

/// 取字符串字段并 trim（缺字段或不是字符串都当空串）。
fn text(p: &Value, key: &str) -> String {
    p.get(key).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
}

/// API Key 明文（解包后 trim；没配置则空串）。
fn read_key(conn: &Connection) -> Result<String, ApiError> {
    Ok(raw_setting(conn, KEY_SETTING)?
        .map(|raw| crate::net::unpack_secret(&raw).trim().to_string())
        .unwrap_or_default())
}

/// JWT 凭据明文对象；行不存在或解不出对象都返回 None（同 Electron 的 readJwtCred）。
fn read_jwt(conn: &Connection) -> Result<Option<Value>, ApiError> {
    let Some(raw) = raw_setting(conn, JWT_SETTING)? else {
        return Ok(None);
    };
    let plain = crate::net::unpack_secret(&raw);
    if plain.trim().is_empty() {
        return Ok(None);
    }
    match serde_json::from_str::<Value>(&plain) {
        Ok(v) if v.is_object() => Ok(Some(v)),
        _ => Ok(None),
    }
}

/// 当前认证方式：JWT 优先（和风官方推荐），其次非空 API Key，否则 none。
/// 判「行在不在」而不是「解得出来」：私钥写坏了也该由 testWeather 报 JWT 错误，
/// 而不是悄悄退化成 key 认证（与 Electron 的 hasWeatherJwt 一致）。
fn auth_mode(conn: &Connection) -> Result<&'static str, ApiError> {
    if raw_setting(conn, JWT_SETTING)?.is_some() {
        return Ok("jwt");
    }
    if !read_key(conn)?.is_empty() {
        return Ok("key");
    }
    Ok("none")
}

/// 回显只给尾号 4 位：完整 Key 由 revealSecret 按需返回，避免设置页常驻明文。
fn key_hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let start = chars.len().saturating_sub(4);
    chars[start..].iter().collect()
}

fn set_weather_key(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let key = text(p, "key");
    db::with_tx(conn, |c| {
        if key.is_empty() {
            // 空串等于清除：不留 {"plain":""} 空壳，否则 authMode 会把「没 Key」判成「有 Key」
            delete_setting(c, KEY_SETTING)?;
        } else {
            put_secret(c, KEY_SETTING, &key)?;
        }
        // 保存成功时就是 key；清除时如实回报剩下的认证方式，面板据此换文案
        let mode = auth_mode(c)?;
        Ok(json!({ "mode": mode, "hint": key_hint(&key) }))
    })
}

fn set_weather_jwt(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let developer_id = text(p, "developerId");
    let project_id = text(p, "projectId");
    let key_id = text(p, "keyId");
    let input_key = text(p, "privateKey");
    db::with_tx(conn, |c| {
        // 编辑已有凭据时私钥允许留空：私钥不回显，面板手里没有旧值，
        // 留空就沿用库里那一个（等价于 Electron 的 '<keep>' 约定）；首次配置仍要求四项齐全。
        let private_key = if input_key.is_empty() {
            match read_jwt(c)? {
                Some(cred) => cred.get("privateKey").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                None => String::new(),
            }
        } else {
            input_key.clone()
        };
        if developer_id.is_empty() || project_id.is_empty() || key_id.is_empty() || private_key.is_empty() {
            return Err(ApiError::invalid("JWT_FIELDS_REQUIRED"));
        }
        let payload = json!({
            "developerId": developer_id.clone(),
            "projectId": project_id.clone(),
            "keyId": key_id.clone(),
            "privateKey": private_key,
        })
        .to_string();
        put_secret(c, JWT_SETTING, &payload)?;
        Ok(json!({
            "mode": "jwt",
            "meta": {
                "developerId": developer_id,
                "projectId": project_id,
                "keyId": key_id,
                "privateKeySet": true
            }
        }))
    })
}

fn clear_weather_jwt(conn: &Connection) -> Result<Value, ApiError> {
    db::with_tx(conn, |c| {
        delete_setting(c, JWT_SETTING)?;
        // 删完 JWT 只剩「有没有 API Key」，所以只会是 key 或 none
        let mode = auth_mode(c)?;
        Ok(json!({ "mode": mode }))
    })
}

/// 按需取明文：设置页默认掩码，用户点「显示」时才调这里。
/// kind 两种写法都认：本文件契约用 key/jwt，渲染层 WeatherSourcePanel 传的是 weatherKey/weatherJwt。
fn reveal_secret(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let kind = text(p, "kind");
    match kind.as_str() {
        "key" | "weatherKey" => Ok(json!({ "value": read_key(conn)? })),
        "jwt" | "weatherJwt" => {
            let private_key = match read_jwt(conn)? {
                Some(cred) => cred.get("privateKey").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                None => String::new(),
            };
            Ok(json!({ "value": private_key }))
        }
        _ => Err(ApiError::invalid("UNKNOWN_SECRET_KIND")),
    }
}

/// 数据源自检：直接复用 qweather::test（GeoAPI + 实时天气），把 {ok, message, ...} 原样回给面板。
/// city 缺省时 qweather::test 自己按「北京」兜底。
fn test_weather(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let city = text(p, "city");
    Ok(crate::qweather::test(conn, &city))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "setWeatherKey" => set_weather_key(conn, p),
        "setWeatherJwt" => set_weather_jwt(conn, p),
        "clearWeatherJwt" => clear_weather_jwt(conn),
        "revealSecret" => reveal_secret(conn, p),
        "testWeather" => test_weather(conn, p),
        // is_weather_method 已经挡过一遍，走到这里说明分派层与本文件不同步
        other => Err(ApiError::not_migrated(&format!("settings:{}", other))),
    }
}
