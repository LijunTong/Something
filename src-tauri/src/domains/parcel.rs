//! 快递领域：单号登记、公司识别、轨迹与归档（对齐 electron/services/parcel.cjs 的本地部分）。
//! refresh / refreshAll / testProvider 依赖物流 HTTP 接口，尚未移植。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

struct Company {
    name: &'static str,
    short: &'static str,
    prefixes: &'static [&'static str],
    kuaidi100: &'static str,
    kdniao: &'static str,
    juhe: &'static str,
}

const COMPANIES: &[Company] = &[
    Company { name: "顺丰速运", short: "SF", prefixes: &["SF"], kuaidi100: "shunfeng", kdniao: "SF", juhe: "sf" },
    Company { name: "中通快递", short: "ZT", prefixes: &["ZT", "ZTO"], kuaidi100: "zhongtong", kdniao: "ZTO", juhe: "zto" },
    Company { name: "圆通速递", short: "YT", prefixes: &["YT", "YTO"], kuaidi100: "yuantong", kdniao: "YTO", juhe: "yto" },
    Company { name: "申通快递", short: "ST", prefixes: &["STO", "ST"], kuaidi100: "shentong", kdniao: "STO", juhe: "sto" },
    Company { name: "韵达速递", short: "YD", prefixes: &["YD"], kuaidi100: "yunda", kdniao: "YD", juhe: "yd" },
    Company { name: "京东物流", short: "JD", prefixes: &["JD", "JDV"], kuaidi100: "jd", kdniao: "JD", juhe: "jd" },
    Company { name: "邮政EMS", short: "EMS", prefixes: &["EMS", "YZ"], kuaidi100: "ems", kdniao: "EMS", juhe: "ems" },
    Company { name: "极兔速递", short: "JT", prefixes: &["JT"], kuaidi100: "jtexpress", kdniao: "JTSD", juhe: "jt" },
    Company { name: "百世快递", short: "HT", prefixes: &["HT"], kuaidi100: "huitongkuaidi", kdniao: "HTKY", juhe: "huitong" },
    Company { name: "德邦快递", short: "DB", prefixes: &["DB"], kuaidi100: "debangwuliu", kdniao: "DBL", juhe: "debang" },
];

const UNKNOWN_COMPANY: &str = "其他快递";

fn find_company(name: &str) -> Option<&'static Company> {
    COMPANIES.iter().find(|c| c.name == name.trim())
}

fn detect_company(no: &str) -> String {
    let s = no.trim().to_uppercase();
    if s.is_empty() {
        return UNKNOWN_COMPANY.to_string();
    }
    for c in COMPANIES {
        for p in c.prefixes {
            if s.starts_with(p) {
                return c.name.to_string();
            }
        }
    }
    UNKNOWN_COMPANY.to_string()
}

fn code_for(provider: &str, company: &str) -> Option<String> {
    let c = find_company(company)?;
    let code = match provider {
        "kuaidi100" => c.kuaidi100,
        "kdniao" => c.kdniao,
        "juhe" => c.juhe,
        _ => "",
    };
    if code.is_empty() {
        None
    } else {
        Some(code.to_string())
    }
}

fn setting_value(conn: &Connection, key: &str) -> Option<Value> {
    let row = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[db::arg(Some(key.into()))]).ok()??;
    let raw = row.get("value").and_then(|v| v.as_str()).unwrap_or("");
    serde_json::from_str::<Value>(raw).ok()
}

fn provider_config(conn: &Connection) -> (String, i64, bool) {
    let raw = setting_value(conn, "parcel").unwrap_or_else(|| json!({}));
    let provider = raw.get("provider").and_then(|v| v.as_str()).unwrap_or("manual").to_string();
    let auto = raw.get("autoRefreshMin").and_then(|v| v.as_i64()).unwrap_or(0);
    let detect = raw.get("detectCompany").and_then(|v| v.as_bool()).unwrap_or(true);
    (provider, auto, detect)
}

fn list(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let mut where_: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    if let Some(s) = p.get("status").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        where_.push("status = ?".into());
        args.push(db::arg(Some(s.to_string())));
    }
    if let Some(b) = p.get("archived").and_then(|v| v.as_bool()) {
        where_.push("archived = ?".into());
        args.push(db::argi(Some(if b { 1 } else { 0 })));
    }
    let sql = format!(
        "SELECT * FROM parcel{} ORDER BY archived ASC, created_at DESC",
        if where_.is_empty() { String::new() } else { format!(" WHERE {}", where_.join(" AND ")) }
    );
    Ok(Value::Array(db::query(conn, &sql, &args)?))
}

fn detail(conn: &Connection, id: &str) -> Result<Value, ApiError> {
    Ok(db::query_one(conn, "SELECT * FROM parcel WHERE id = ?", &[db::arg(Some(id.into()))])?.unwrap_or(Value::Null))
}

fn tracks(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = p
        .as_str()
        .map(|s| s.to_string())
        .or_else(|| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    Ok(Value::Array(db::query(
        conn,
        "SELECT * FROM parcel_track WHERE parcel_id = ? ORDER BY node_time DESC",
        &[db::arg(Some(id))],
    )?))
}

fn add(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let numbers: Vec<String> = p
        .get("numbers")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let picked = p.get("company").and_then(|v| v.as_str()).unwrap_or("");
    let picked_name = find_company(picked).map(|c| c.name.to_string());
    let alias = p.get("alias").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string());
    let note = p.get("note").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string());
    let phone_tail = p.get("phoneTail").and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let (provider, _, _) = provider_config(conn);
    let now = db::now_ms();
    db::with_tx(conn, |c| {
        let mut created: Vec<Value> = Vec::new();
        for no in &numbers {
            if db::query_one(c, "SELECT 1 FROM parcel WHERE tracking_no = ?", &[db::arg(Some(no.clone()))])?.is_some() {
                continue;
            }
            let company = picked_name.clone().unwrap_or_else(|| detect_company(no));
            let courier = code_for(&provider, &company);
            let id = db::uid("parcel");
            db::exec(
                c,
                "INSERT INTO parcel (id,company,tracking_no,alias,note,status,pickup_code,station,eta_at,archived,privacy_masked,created_at,updated_at,courier_code,phone_tail,provider) \
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    db::arg(Some(id.clone())),
                    db::arg(Some(company)),
                    db::arg(Some(no.clone())),
                    db::arg(alias.clone()),
                    db::arg(note.clone()),
                    db::arg(Some("在途".into())),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    db::argi(Some(0)),
                    db::argi(Some(1)),
                    db::argi(Some(now)),
                    db::argi(Some(now)),
                    db::arg(courier),
                    db::arg(phone_tail.clone()),
                    db::arg(Some(provider.clone())),
                ],
            )?;
            if let Some(row) = db::query_one(c, "SELECT * FROM parcel WHERE id = ?", &[db::arg(Some(id))])? {
                created.push(row);
            }
        }
        Ok(Value::Array(created))
    })
}

fn archive(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = p
        .as_str()
        .map(|s| s.to_string())
        .or_else(|| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    db::with_tx(conn, |c| {
        db::exec(
            c,
            "UPDATE parcel SET archived = 1, updated_at = ? WHERE id = ?",
            &[db::argi(Some(db::now_ms())), db::arg(Some(id.clone()))],
        )?;
        detail(c, &id)
    })
}

fn toggle_privacy(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let masked = p.get("masked").and_then(|v| v.as_bool()).unwrap_or(false);
    db::with_tx(conn, |c| {
        db::exec(
            c,
            "UPDATE parcel SET privacy_masked = ?, updated_at = ? WHERE id = ?",
            &[db::argi(Some(if masked { 1 } else { 0 })), db::argi(Some(db::now_ms())), db::arg(Some(id.clone()))],
        )?;
        detail(c, &id)
    })
}

fn to_todo_info(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = p
        .as_str()
        .map(|s| s.to_string())
        .or_else(|| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    let row = db::query_one(conn, "SELECT * FROM parcel WHERE id = ?", &[db::arg(Some(id))])?
        .ok_or_else(|| ApiError::new("PARCEL_NOT_FOUND", "包裹不存在"))?;
    let mut bits: Vec<String> = Vec::new();
    if let Some(code) = row.get("pickupCode").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        bits.push(format!("取件码 {}", code));
    }
    if let Some(st) = row.get("station").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        bits.push(st.to_string());
    }
    if let Some(n) = row.get("note").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        bits.push(n.to_string());
    }
    let company = row.get("company").and_then(|v| v.as_str()).unwrap_or("");
    Ok(json!({
        "title": format!("取{}快递", company),
        "dueAt": row.get("etaAt").cloned().unwrap_or(Value::Null),
        "note": if bits.is_empty() { Value::Null } else { json!(bits.join(" · ")) },
    }))
}

fn companies() -> Value {
    json!(COMPANIES
        .iter()
        .map(|c| json!({ "name": c.name, "short": c.short }))
        .collect::<Vec<_>>())
}

fn providers(conn: &Connection) -> Result<Value, ApiError> {
    let (active, _, _) = provider_config(conn);
    // 凭据以 secret.pack 加密存在 app_setting 里，这里只判断「是否配置过」，不返回任何明文
    let has = |key: &str| -> bool {
        db::query_one(conn, "SELECT 1 FROM app_setting WHERE key = ?", &[db::arg(Some(key.into()))])
            .ok()
            .flatten()
            .is_some()
    };
    let rows = vec![
        json!({"id":"manual","name":"手动维护","site":"","desc":"不调用任何物流接口，单号、状态与轨迹都由你自己维护","fields":[],"active":active=="manual","configured":true,"filled":[],"hints":{}}),
        json!({"id":"kuaidi100","name":"快递100","site":"https://www.kuaidi100.com/","desc":"实时查询接口，需要 Customer 编码与授权 Key；查询时要能识别出快递公司","fields":[{"key":"customer","label":"Customer 编码","placeholder":"快递100 后台的顾客编码","secret":false},{"key":"key","label":"授权 Key","placeholder":"快递100 后台的授权 Key","secret":true}],"active":active=="kuaidi100","configured":has("parcelKey_kuaidi100"),"filled":[],"hints":{}}),
        json!({"id":"kdniao","name":"快递鸟","site":"https://www.kdniao.com/","desc":"即时查询接口，需要 EBusinessID 与 AppKey；顺丰等快递要填收件人手机号后四位","fields":[{"key":"ebusinessId","label":"EBusinessID","placeholder":"快递鸟的用户 ID","secret":false},{"key":"appKey","label":"AppKey","placeholder":"快递鸟的 AppKey","secret":true}],"active":active=="kdniao","configured":has("parcelKey_kdniao"),"filled":[],"hints":{}}),
        json!({"id":"juhe","name":"聚合数据","site":"https://www.juhe.cn/docs/api/id/43","desc":"快递查询接口，只需要一个 API Key，按查询次数计费","fields":[{"key":"key","label":"API Key","placeholder":"聚合数据后台的 API Key","secret":true}],"active":active=="juhe","configured":has("parcelKey_juhe"),"filled":[],"hints":{}}),
    ];
    Ok(Value::Array(rows))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "list" => list(conn, p),
        "get" => {
            let id = p
                .as_str()
                .map(|s| s.to_string())
                .or_else(|| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .unwrap_or_default();
            detail(conn, &id)
        }
        "tracks" => tracks(conn, p),
        "add" => add(conn, p),
        "archive" => archive(conn, p),
        "togglePrivacy" => toggle_privacy(conn, p),
        "toTodoInfo" => to_todo_info(conn, p),
        "companies" => Ok(companies()),
        "providers" => providers(conn),
        "detectCompany" => {
            let no = p.get("no").and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!(detect_company(no)))
        }
        "refresh" | "refreshAll" | "testProvider" => Err(ApiError::new(
            "NOT_MIGRATED",
            "Tauri 版暂未接入物流查询接口（refresh/refreshAll/testProvider）",
        )),
        other => Err(ApiError::not_migrated(&format!("parcel:{}", other))),
    }
}
