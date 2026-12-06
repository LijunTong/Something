// 设置域：默认值与合并规则对齐 electron/services/settings.cjs 的 DEFAULTS / readAll / set。
// 凭据类内部键不进 all()；备份/恢复/导出等重型能力仍在迁移中。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

fn defaults() -> Value {
    json!({
        "appearance": { "theme": "浅色", "accent": "#141414", "font": "中", "sidebarExpand": true },
        "notify": {
            "inApp": true, "desktop": true, "systemOnlyAway": true,
            "weather": true, "schedule": true, "todo": true,
            "pomodoro": true, "mail": true,
            "dndOn": false, "dndStart": "22:00", "dndEnd": "08:00", "privacy": "summary",
            "sounds": { "weather": "蜂鸣", "schedule": "蜂鸣", "todo": "蜂鸣", "pomodoro": "蜂鸣", "mail": "蜂鸣" }
        },
        "shortcuts": { "search": "Ctrl+K", "newTodo": "N", "focus": "F" },
        "window": { "closeToTray": true, "minimizeToTray": false, "launchAtLogin": false },
        "update": { "ignored": "", "snoozeUntil": 0, "autoCheck": true },
        // 代理：auto=系统代理/环境变量，off=直连，custom=用 proxy 里的地址（见 src/net.rs）
        "network": { "proxyMode": "auto", "proxy": "" },
        "backup": { "auto": true, "path": "", "freq": "每天", "encrypted": false, "passwordSet": false, "keep": 10, "lastAt": null, "lastFile": null },
        "weather": {
            "source": "qweather", "host": "", "geoHost": "", "cacheMin": 5, "refreshMin": 5, "authType": "jwt",
            "offlineCache": true, "alertPush": true, "broadcast": true, "unit": "C",
            "apiKeySet": false, "apiKeyHint": "", "jwtSet": false, "jwtMeta": null, "authMode": "none"
        },
        "feed": { "defaultInterval": 360, "keepContent": true },
        "mail": { "autoSyncMin": 15 },
        "mcp": { "enabled": false, "port": null },
        "modules": { "dashboard": true, "weather": true, "schedule": true, "todo": true, "project": true, "pomodoro": true, "feed": true, "mail": true, "notice": true },
        "home": {
            "locked": false,
            "layout": [
                { "key": "weather", "x": 0, "y": 0, "w": 1, "h": 6 },
                { "key": "schedule", "x": 1, "y": 0, "w": 2, "h": 6 },
                { "key": "todo", "x": 0, "y": 6, "w": 1, "h": 6 },
                { "key": "pomodoro", "x": 1, "y": 6, "w": 1, "h": 7 },
                { "key": "feed", "x": 0, "y": 12, "w": 1, "h": 6 },
                { "key": "mail", "x": 1, "y": 13, "w": 2, "h": 6 },
                { "key": "notice", "x": 0, "y": 18, "w": 1, "h": 5 }
            ]
        },
        "widgets": { "items": [], "useTransparent": true }
    })
}

const INTERNAL_KEYS: &[&str] = &[
    "weatherKey",
    "qweatherJwt",
    "noticeReadAt",
    "noticeDerivedRead",
    "noticeDismissed",
    "notifyEmitted",
    "mcpToken",
];

fn is_internal(key: &str) -> bool {
    INTERNAL_KEYS.contains(&key)
}

fn stored(conn: &Connection, key: &str) -> Result<Option<Value>, ApiError> {
    let Some(row) = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[json!(key)])? else {
        return Ok(None);
    };
    let raw = row.get("value").cloned().unwrap_or(Value::Null);
    Ok(Some(match raw {
        Value::String(s) => serde_json::from_str::<Value>(&s).unwrap_or(Value::String(s)),
        other => other,
    }))
}

/// 后台线程（天气播报等）读整份设置用；只读、不写入。
pub fn read_all(conn: &Connection) -> Result<Value, ApiError> {
    let base = defaults();
    let mut out: Map<String, Value> = base.as_object().cloned().unwrap_or_default();
    let rows = db::query(conn, "SELECT key, value FROM app_setting", &[])?;
    for r in rows {
        let key = r.get("key").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        if is_internal(&key) || !out.contains_key(&key) {
            continue;
        }
        let raw = r.get("value").cloned().unwrap_or(Value::Null);
        let parsed = match raw {
            Value::String(s) => serde_json::from_str::<Value>(&s).unwrap_or(Value::String(s)),
            other => other,
        };
        let merged = match (out.get(&key), parsed) {
            (Some(Value::Object(prev)), Value::Object(next)) => {
                let mut m = prev.clone();
                for (k, v) in next {
                    m.insert(k, v);
                }
                Value::Object(m)
            }
            (_, v) => v,
        };
        out.insert(key, merged);
    }
    // 历史配置清理：快捷添加与视图切换已经移除。
    if let Some(Value::Object(sc)) = out.get_mut("shortcuts") {
        sc.remove("quickAdd");
        sc.remove("viewSwitch");
    }
    // 物流功能已整体移除（见 migrations/015、016）：旧库里残留的快递键在读取时一并丢掉，
    // 免得渲染层拿到 modules.parcel / home.layout[].key='parcel' 这类死字段。
    if let Some(Value::Object(mods)) = out.get_mut("modules") {
        mods.remove("parcel");
    }
    if let Some(Value::Object(home)) = out.get_mut("home") {
        if let Some(Value::Array(layout)) = home.get_mut("layout") {
            layout.retain(|c| c.get("key").and_then(|v| v.as_str()) != Some("parcel"));
        }
    }
    if let Some(Value::Object(notify)) = out.get_mut("notify") {
        notify.remove("parcel");
        if let Some(Value::Object(sounds)) = notify.get_mut("sounds") {
            sounds.remove("parcel");
        }
    }
    if let Some(Value::Object(w)) = out.get_mut("widgets") {
        if let Some(Value::Array(items)) = w.get_mut("items") {
            items.retain(|c| c.get("card").and_then(|v| v.as_str()) != Some("parcel"));
        }
    }
    Ok(Value::Object(out))
}

fn write_key(conn: &Connection, key: &str, value: &Value) -> Result<(), ApiError> {
    db::exec(
        conn,
        "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)",
        &[json!(key), json!(serde_json::to_string(value).unwrap_or_default())],
    )?;
    Ok(())
}

/// 把 network 段（代理设置）下发给 net 模块：启动时与每次保存设置后各调一次。
/// net 不读库，代理是进程内全局状态，这样 RSS / 天气 / 更新检查共用一份配置。
pub fn apply_network(all: &Value) {
    let n = all.get("network");
    let mode = n.and_then(|x| x.get("proxyMode")).and_then(|x| x.as_str()).unwrap_or("auto");
    let url = n.and_then(|x| x.get("proxy")).and_then(|x| x.as_str()).unwrap_or("");
    crate::net::set_proxy_config(mode, url);
}

/// 邮件自动同步间隔（分钟），0 表示关闭；读不到就按默认 15 分钟。
pub fn mail_auto_sync_min(conn: &Connection) -> i64 {
    read_all(conn)
        .ok()
        .and_then(|all| all.get("mail").and_then(|m| m.get("autoSyncMin")).and_then(|v| v.as_i64()))
        .unwrap_or(15)
}

fn set(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let Some(dto) = p.as_object() else {
        return Err(ApiError::invalid("设置必须是对象"));
    };
    let all = db::with_tx(conn, |tx| {
        let base = defaults();
        for (k, v) in dto.iter() {
            if is_internal(k) {
                continue;
            }
            let prev = stored(tx, k)?;
            let merged = match base.get(k) {
                Some(Value::Object(_)) => {
                    let mut m = match prev {
                        Some(Value::Object(o)) => o,
                        _ => Map::new(),
                    };
                    if let Value::Object(next) = v {
                        for (kk, vv) in next {
                            m.insert(kk.clone(), vv.clone());
                        }
                    }
                    Value::Object(m)
                }
                _ => v.clone(),
            };
            write_key(tx, k, &merged)?;
        }
        let keys: Vec<String> = dto.keys().cloned().collect();
        db::exec(
            tx,
            "INSERT INTO operation_log (action, detail, created_at) VALUES (?,?,?)",
            &[json!("settings.set"), json!(keys.join(",")), json!(db::now_ms())],
        )?;
        read_all(tx)
    })?;
    // 保存后立刻生效，不必重启应用
    apply_network(&all);
    Ok(all)
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "all" => read_all(conn),
        "get" => {
            // 渲染层两种调用形态都有：settings.get('weather') 与 settings.get({ key })
            let key = match p {
                Value::String(s) => s.clone(),
                other => db::s(other, "key")
                    .or_else(|| db::s(other, "section"))
                    .ok_or_else(|| ApiError::invalid("key 必填"))?,
            };
            match stored(conn, &key)? {
                Some(v) => Ok(v),
                None => Ok(defaults().get(&key).cloned().unwrap_or(Value::Null)),
            }
        }
        "set" => set(conn, p),
        other => Err(ApiError::not_migrated(&format!("settings:{}", other))),
    }
}

