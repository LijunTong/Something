//! 快递领域：单号登记、公司识别、轨迹与归档（对齐 electron/services/parcel.cjs 的本地部分）。
//! refresh / refreshAll / testProvider 走 parcel_api 的真实物流接口（快递100 / 快递鸟 / 聚合数据）。
use crate::db::{self, ApiError};
use crate::parcel_api;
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

/// 本机相对 UTC 的偏移（分钟，东八区为 +480），口径同 schedule / notification。
fn local_offset_min(conn: &Connection) -> i64 {
    db::scalar_i64(
        conn,
        "SELECT CAST(ROUND((julianday('now','localtime') - julianday('now')) * 1440.0) AS INTEGER)",
        &[],
    )
    .unwrap_or(0)
}

/// 行里的文本列（NULL 视作空串，与 JS 的 String(x || '') 同义）。
fn text_of(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// 非空字符串：空串按缺省处理（对应 JS 的 `x || fallback`）。
fn non_empty(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// 数字列的文本形式，用于拼判重键（JS 里数字隐式转字符串）。
fn num_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// 读取某个数据源的凭据对象：app_setting 里存的是 {"plain":"<凭据 JSON>"}。
fn read_credential(conn: &Connection, provider: &str) -> Value {
    let key = match parcel_api::credential_key(provider) {
        Some(k) => k,
        None => return json!({}),
    };
    let raw = match setting_value(conn, key) {
        Some(v) => v.as_str().unwrap_or("").to_string(),
        None => return json!({}),
    };
    let plain = parcel_api::unpack_secret(&raw);
    if plain.trim().is_empty() {
        return json!({});
    }
    match serde_json::from_str::<Value>(&plain) {
        Ok(v @ Value::Object(_)) => v,
        _ => json!({}),
    }
}

/// 必填凭据是否齐全；不齐就返回给用户的结构化提示（不打接口、不编造轨迹）。
fn missing_credential(provider: &str, credential: &Value) -> Option<String> {
    let filled = |k: &str| {
        credential
            .get(k)
            .map(|v| match v {
                Value::String(s) => !s.trim().is_empty(),
                Value::Null => false,
                _ => true,
            })
            .unwrap_or(false)
    };
    let (label, fields) = match provider {
        "kuaidi100" => ("快递100", "Customer 编码与授权 Key"),
        "kdniao" => ("快递鸟", "EBusinessID 与 AppKey"),
        "juhe" => ("聚合数据", "API Key"),
        _ => return Some(format!("未配置物流数据源，无法查询轨迹")),
    };
    let ok = match provider {
        "kuaidi100" => filled("customer") && filled("key"),
        "kdniao" => filled("ebusinessId") && filled("appKey"),
        "juhe" => filled("key"),
        _ => false,
    };
    if ok {
        None
    } else {
        Some(format!(
            "还没有配置{}的凭据：到「数据源」里填写{}后再刷新",
            label, fields
        ))
    }
}

/// 刷新入参兼容旧版：直接给 id，或 {id, company, phoneTail}。
fn normalize_refresh(p: &Value) -> (String, Option<String>, Option<String>) {
    if let Some(id) = p.as_str() {
        return (id.to_string(), None, None);
    }
    (
        p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        non_empty(p.get("company")),
        non_empty(p.get("phoneTail")),
    )
}

/// 把一次查询结果落库（对齐 parcel.cjs 的 applyResult）：按 (node_time, description) 判重插入轨迹，
/// 状态只前进不后退，取件码/取件点新值优先，最后回写整行。返回 (新增条数, 状态是否变化)。
fn apply_result(
    conn: &Connection,
    row: &Value,
    provider: &str,
    courier_code: Option<&str>,
    phone_tail: &str,
    result: &Value,
) -> Result<(i64, bool), ApiError> {
    let id = text_of(row, "id");
    let now = db::now_ms();
    let mut seen: Vec<String> = Vec::new();
    for t in db::query(
        conn,
        "SELECT node_time, description FROM parcel_track WHERE parcel_id = ?",
        &[db::arg(Some(id.clone()))],
    )? {
        seen.push(format!(
            "{}|{}",
            num_text(t.get("nodeTime")),
            t.get("description").and_then(|v| v.as_str()).unwrap_or("")
        ));
    }

    let empty: Vec<Value> = Vec::new();
    let traces = result
        .get("traces")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let mut added = 0i64;
    for trace in traces {
        let node_time = trace.get("nodeTime").and_then(|v| v.as_i64()).unwrap_or(0);
        let description = trace
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let key = format!("{}|{}", node_time, description);
        if seen.iter().any(|k| k == &key) {
            continue;
        }
        seen.push(key);
        db::exec(
            conn,
            "INSERT INTO parcel_track (id, parcel_id, node_time, description, location) VALUES (?, ?, ?, ?, ?)",
            &[
                db::arg(Some(db::uid("track"))),
                db::arg(Some(id.clone())),
                db::argi(Some(node_time)),
                db::arg(Some(description.to_string())),
                db::arg(non_empty(trace.get("location"))),
            ],
        )?;
        added += 1;
    }

    let prev_raw = text_of(row, "status");
    let prev_status = if prev_raw.is_empty() {
        "在途".to_string()
    } else {
        prev_raw
    };
    let next_raw = text_of(result, "status");
    let next_status = if next_raw.is_empty() {
        prev_status.clone()
    } else {
        next_raw
    };
    let status = if parcel_api::status_rank(&next_status) >= parcel_api::status_rank(&prev_status) {
        next_status
    } else {
        prev_status.clone()
    };
    let status_changed = status != prev_status;
    let pickup_code = non_empty(result.get("pickupCode")).or_else(|| non_empty(row.get("pickupCode")));
    let station = non_empty(result.get("station")).or_else(|| non_empty(row.get("station")));
    let updated_at = if added > 0 || status_changed {
        now
    } else {
        row.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(now)
    };

    db::exec(
        conn,
        "UPDATE parcel SET status = ?, pickup_code = ?, station = ?, provider = ?, courier_code = ?, \
         phone_tail = ?, provider_state = ?, last_sync_at = ?, last_error = NULL, updated_at = ? WHERE id = ?",
        &[
            db::arg(Some(status)),
            db::arg(pickup_code),
            db::arg(station),
            db::arg(Some(provider.to_string())),
            db::arg(courier_code.map(|s| s.to_string())),
            db::arg(non_empty(Some(&Value::String(phone_tail.to_string())))),
            db::arg(non_empty(result.get("state"))),
            db::argi(Some(now)),
            db::argi(Some(updated_at)),
            db::arg(Some(id)),
        ],
    )?;
    Ok((added, status_changed))
}

/// 查询失败时只记错误，不覆盖已有轨迹与状态（对齐 saveFailure）。
fn save_failure(conn: &Connection, id: &str, provider: &str, code: &str, message: &str) {
    let detail = format!(
        "{}|{}",
        if code.is_empty() { "PROVIDER_ERROR" } else { code },
        if message.is_empty() { "查询失败" } else { message }
    );
    let _ = db::exec(
        conn,
        "UPDATE parcel SET provider = ?, last_sync_at = ?, last_error = ? WHERE id = ?",
        &[
            db::arg(Some(provider.to_string())),
            db::argi(Some(db::now_ms())),
            db::arg(Some(detail)),
            db::arg(Some(id.to_string())),
        ],
    );
}

/// 刷新单个包裹：失败不抛错，错误放在 error 字段里返回（只影响这一个包裹）。
fn refresh(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let (id, picked_company, picked_phone) = normalize_refresh(p);
    let (provider, _, _) = provider_config(conn);
    let mut row = match db::query_one(
        conn,
        "SELECT * FROM parcel WHERE id = ?",
        &[db::arg(Some(id.clone()))],
    )? {
        Some(r) => r,
        None => {
            return Ok(json!({
                "parcel": Value::Null,
                "provider": provider,
                "added": 0,
                "statusChanged": false,
                "error": { "code": "PARCEL_NOT_FOUND", "message": "包裹不存在，可能已被删除" }
            }))
        }
    };

    // 入参里的公司/手机尾号优先，缺省沿用库里的值
    let company = picked_company.unwrap_or_else(|| text_of(&row, "company"));
    let phone_tail = picked_phone.unwrap_or_else(|| text_of(&row, "phoneTail"));
    let courier = code_for(&provider, &company);
    let courier_now = courier.clone().unwrap_or_default();
    if company != text_of(&row, "company")
        || phone_tail != text_of(&row, "phoneTail")
        || courier_now != text_of(&row, "courierCode")
    {
        db::with_tx(conn, |c| {
            db::exec(
                c,
                "UPDATE parcel SET company = ?, phone_tail = ?, courier_code = ?, provider = ? WHERE id = ?",
                &[
                    db::arg(Some(company.clone())),
                    db::arg(non_empty(Some(&Value::String(phone_tail.clone())))),
                    db::arg(courier.clone()),
                    db::arg(Some(provider.clone())),
                    db::arg(Some(id.clone())),
                ],
            )?;
            Ok(())
        })?;
        row = match db::query_one(
            conn,
            "SELECT * FROM parcel WHERE id = ?",
            &[db::arg(Some(id.clone()))],
        )? {
            Some(r) => r,
            None => row,
        };
    }

    if provider == "manual" {
        let message = "当前是手动维护模式：到「数据源」里选择快递接口后即可自动查询轨迹";
        save_failure(conn, &id, &provider, "PARCEL_NO_PROVIDER", message);
        let parcel = detail(conn, &id)?;
        return Ok(json!({
            "parcel": parcel,
            "provider": provider,
            "added": 0,
            "statusChanged": false,
            "error": { "code": "PARCEL_NO_PROVIDER", "message": message }
        }));
    }
    if !parcel_api::is_known(&provider) {
        let message = format!("未知的物流数据源：{}", provider);
        save_failure(conn, &id, &provider, "PROVIDER_ERROR", &message);
        let parcel = detail(conn, &id)?;
        return Ok(json!({
            "parcel": parcel,
            "provider": provider,
            "added": 0,
            "statusChanged": false,
            "error": { "code": "PROVIDER_ERROR", "message": message }
        }));
    }

    let credential = read_credential(conn, &provider);
    if let Some(message) = missing_credential(&provider, &credential) {
        save_failure(conn, &id, &provider, "PARCEL_NO_KEY", &message);
        let parcel = detail(conn, &id)?;
        return Ok(json!({
            "parcel": parcel,
            "provider": provider,
            "added": 0,
            "statusChanged": false,
            "error": { "code": "PARCEL_NO_KEY", "message": message }
        }));
    }

    let input = parcel_api::QueryInput {
        provider: provider.clone(),
        no: text_of(&row, "trackingNo"),
        code: courier_now,
        phone: phone_tail.clone(),
        credential,
        tz_offset_min: local_offset_min(conn),
    };
    match parcel_api::query(&input) {
        Ok(result) => {
            let (added, status_changed) =
                db::with_tx(conn, |c| apply_result(c, &row, &provider, courier.as_deref(), &phone_tail, &result))?;
            let parcel = detail(conn, &id)?;
            Ok(json!({
                "parcel": parcel,
                "provider": provider,
                "added": added,
                "statusChanged": status_changed,
                "error": Value::Null
            }))
        }
        Err(err) => {
            save_failure(conn, &id, &provider, &err.code, &err.message);
            let parcel = detail(conn, &id)?;
            Ok(json!({
                "parcel": parcel,
                "provider": provider,
                "added": 0,
                "statusChanged": false,
                "error": { "code": err.code, "message": err.message }
            }))
        }
    }
}

/// 批量刷新：默认跳过已签收，force 时全部；逐个串行（HTTP 期间 db 锁已被外层持有），
/// 汇总返回 {total, added, changed, failed, provider, errors}，不整体抛错。
fn refresh_all(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let force = p.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    let rows = db::query(conn, "SELECT id, status FROM parcel WHERE archived = 0", &[])?;
    let targets: Vec<Value> = rows
        .into_iter()
        .filter(|r| force || text_of(r, "status") != "已签收")
        .collect();
    let (provider, _, _) = provider_config(conn);
    if targets.is_empty() {
        return Ok(json!({
            "total": 0,
            "added": 0,
            "changed": 0,
            "failed": 0,
            "provider": provider,
            "errors": []
        }));
    }

    let mut added = 0i64;
    let mut changed = 0i64;
    let mut failed = 0i64;
    let mut errors: Vec<String> = Vec::new();
    for target in &targets {
        let id = text_of(target, "id");
        let one = refresh(conn, &json!(id))?;
        added += one.get("added").and_then(|v| v.as_i64()).unwrap_or(0);
        if one
            .get("statusChanged")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            changed += 1;
        }
        if let Some(err) = one.get("error").filter(|v| !v.is_null()) {
            failed += 1;
            let message = err
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if errors.len() < 3 && !errors.iter().any(|e| e == &message) {
                errors.push(message);
            }
        }
    }
    Ok(json!({
        "total": targets.len() as i64,
        "added": added,
        "changed": changed,
        "failed": failed,
        "provider": provider,
        "errors": errors
    }))
}

/// 试连数据源：不写库，只回报能否拿到轨迹。
fn test_provider(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let (active, _, _) = provider_config(conn);
    let provider = non_empty(p.get("provider")).unwrap_or(active);
    if !parcel_api::is_known(&provider) {
        return Ok(json!({
            "ok": false,
            "code": "PROVIDER_ERROR",
            "message": format!("未知的数据源：{}", provider)
        }));
    }
    if provider == "manual" {
        return Ok(json!({
            "ok": false,
            "code": "PARCEL_NO_PROVIDER",
            "message": "手动维护模式不调用任何接口"
        }));
    }
    let no = p.get("no").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if no.is_empty() {
        return Ok(json!({
            "ok": false,
            "code": "TRACKING_NOT_FOUND",
            "message": "填一个真实的快递单号再测试，否则无法验证签名与返回格式"
        }));
    }

    // 面板上手填的值覆盖已存凭据
    let mut credential = read_credential(conn, &provider);
    if let (Some(Value::Object(extra)), Value::Object(base)) = (p.get("values"), &mut credential) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    if let Some(message) = missing_credential(&provider, &credential) {
        return Ok(json!({
            "ok": false,
            "code": "PARCEL_NO_KEY",
            "message": message
        }));
    }

    let company = p
        .get("company")
        .and_then(|v| v.as_str())
        .filter(|s| find_company(s).is_some())
        .map(|s| s.to_string())
        .unwrap_or_else(|| detect_company(&no));
    let input = parcel_api::QueryInput {
        provider: provider.clone(),
        no: no.clone(),
        code: code_for(&provider, &company).unwrap_or_default(),
        phone: p
            .get("phoneTail")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        credential,
        tz_offset_min: local_offset_min(conn),
    };
    match parcel_api::query(&input) {
        Ok(result) => {
            let count = result
                .get("traces")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let status = text_of(&result, "status");
            Ok(json!({
                "ok": true,
                "code": "OK",
                "message": format!("接口已连通，返回 {} 条轨迹（识别状态：{}）", count, status),
                "company": company,
                "status": status,
                "traces": count as i64
            }))
        }
        Err(err) => {
            let code = if err.code.is_empty() {
                "PROVIDER_ERROR".to_string()
            } else {
                err.code
            };
            let message = if err.message.is_empty() {
                "测试失败".to_string()
            } else {
                err.message
            };
            Ok(json!({ "ok": false, "code": code, "message": message }))
        }
    }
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
        "refresh" => refresh(conn, p),
        "refreshAll" => refresh_all(conn, p),
        "testProvider" => test_provider(conn, p),
        other => Err(ApiError::not_migrated(&format!("parcel:{}", other))),
    }
}
