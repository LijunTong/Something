// schedule 域：日程 CRUD、重复展开、冲突检测、ICS 导入导出。
// 逐方法对齐 electron/services/schedule.cjs；错误码沿用 Electron 版字面量，
// 因为 registry 直接把 err.message 当 code 返回给渲染层。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

const DAY: i64 = 86_400_000;
/// JS Number.MAX_SAFE_INTEGER：range 不传 to 时的上界。
const MAX_TS: i64 = 9_007_199_254_740_991;

// ---------------- 入参读取 ----------------

/// IPC 里 get/remove/calendarUsage/removeCalendar 传的是裸字符串 id，其余传对象。
fn id_of(p: &Value) -> Option<String> {
    match p {
        Value::String(s) => Some(s.clone()),
        Value::Object(_) => db::s(p, "id"),
        _ => None,
    }
}

/// JS 的 truthy 判定：''、0、null、false 为假。
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `dto.x || null`：空串、0、false 一律当没填。
fn text_or_null(v: Option<&Value>) -> Value {
    match v {
        Some(x) if truthy(x) => x.clone(),
        _ => Value::Null,
    }
}

// ---------------- 日历（公历）换算 ----------------
// std 没有时区接口，也不用 chrono；这里用整数公历算法 + SQLite 的 localtime 求本机偏移。

/// 公历 → 距 1970-01-01 的天数（Howard Hinnant 算法）。
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 距 1970-01-01 的天数 → (年, 月, 日)。
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 本机相对 UTC 的偏移（分钟，东八区为 +480）。
/// 借 SQLite 的 localtime 求差：与 JS Date 用的本地区间是同一个来源。
fn local_offset_min(conn: &Connection) -> i64 {
    db::scalar_i64(
        conn,
        "SELECT CAST(ROUND((julianday('now','localtime') - julianday('now')) * 1440.0) AS INTEGER)",
        &[],
    )
    .unwrap_or(0)
}

/// 时间戳 → 本地 (年, 月1-12, 日, 时, 分, 秒)。
fn local_parts(ts: i64, off_min: i64) -> (i64, i64, i64, i64, i64, i64) {
    let local = ts + off_min * 60_000;
    let days = local.div_euclid(DAY);
    let rem = local.rem_euclid(DAY);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, rem / 3_600_000, (rem / 60_000) % 60, (rem / 1_000) % 60)
}

/// 本地 (年, 月0-11, 日, 时, 分) → 时间戳。
/// 日大于当月天数时向后溢出，与 `new Date(y, m, d, h, min)` 一致；秒固定为 0。
fn monthly_instant(y: i64, m0: i64, d: i64, hh: i64, mm: i64, off_min: i64) -> i64 {
    let y2 = y + m0.div_euclid(12);
    let m2 = m0.rem_euclid(12) + 1;
    let days = days_from_civil(y2, m2, 1) + (d - 1);
    days * DAY + hh * 3_600_000 + mm * 60_000 - off_min * 60_000
}

/// 按月推进一格：月份取 cursor 的，日/时分固定取原始开始时间（复刻 JS 版写法）。
fn step_month(cursor: i64, d: i64, hh: i64, mm: i64, off_min: i64) -> i64 {
    let (y, m, _, _, _, _) = local_parts(cursor, off_min);
    // m 是 1-based 的当前月，正好等于「下一个月」的 0-based 索引。
    monthly_instant(y, m, d, hh, mm, off_min)
}

// ---------------- 行转换 ----------------

fn calendars(conn: &Connection) -> Result<Value, ApiError> {
    Ok(Value::Array(db::query(
        conn,
        "SELECT * FROM schedule_calendar ORDER BY sort ASC",
        &[],
    )?))
}

/// 默认分组：删除其它分组时承接其中的日程；标记丢失时退回排序最前的一条。
fn default_calendar(conn: &Connection) -> Result<Option<Value>, ApiError> {
    if let Some(row) = db::query_one(
        conn,
        "SELECT * FROM schedule_calendar WHERE is_default = 1 ORDER BY sort ASC LIMIT 1",
        &[],
    )? {
        return Ok(Some(row));
    }
    Ok(db::query_one(
        conn,
        "SELECT * FROM schedule_calendar ORDER BY sort ASC LIMIT 1",
        &[],
    )?)
}

fn get_one(conn: &Connection, id: &str) -> Result<Option<Value>, ApiError> {
    Ok(db::query_one(
        conn,
        "SELECT s.*, c.name AS calendar_name, c.color AS calendar_color \
         FROM schedule s LEFT JOIN schedule_calendar c ON c.id = s.calendar_id \
         WHERE s.id = ?",
        &[json!(id)],
    )?)
}

/// 展开出来的一条实例：复制原行并补 instanceAt / occurrence。
fn instance(row: &Value, at: i64) -> Value {
    if let Value::Object(m) = row {
        let mut m: Map<String, Value> = m.clone();
        m.insert("instanceAt".to_string(), json!(at));
        m.insert("occurrence".to_string(), json!(true));
        Value::Object(m)
    } else {
        row.clone()
    }
}

/// 所属日历是否可见；没有分类的日程（calendarId 为 NULL）一律显示。
/// 默认分组恒显示：v1 遗留数据里默认分组的 visible 可能是 0，而「新建日程」默认落到它，
/// 若继续按 visible 过滤，用户新建成功后事件永远不出现（看起来像数据丢失）。
fn calendar_visible(row: &Value) -> bool {
    match row.get("calendarId") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) if s.is_empty() => true,
        _ => {
            if row.get("calendarDefault").map(truthy).unwrap_or(false) {
                return true;
            }
            row.get("calendarVisible").map(truthy).unwrap_or(false)
        }
    }
}

fn sort_key(v: &Value) -> i64 {
    db::i64v(v, "instanceAt")
        .or_else(|| db::i64v(v, "startAt"))
        .unwrap_or(0)
}

// ---------------- 重复展开 ----------------

/// 把一条重复日程展开成 range 内的若干实例。
fn expand(row: &Value, from: i64, to: i64, off_min: i64) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let start = db::i64v(row, "startAt").unwrap_or(0);
    let end = db::i64v(row, "endAt").unwrap_or(0);
    let dur = end - start;
    let rule = row
        .get("recurRule")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if rule.is_empty() {
        if start <= to && end >= from {
            out.push(row.clone());
        }
        return out;
    }

    if rule == "daily" || rule == "weekly" {
        let step = if rule == "daily" { DAY } else { DAY * 7 };
        let mut t = start;
        if t < from {
            let n = (from - t + step - 1) / step;
            t += n * step;
        }
        let mut guard = 0;
        while t <= to && guard < 800 {
            if t + dur >= from {
                out.push(instance(row, t));
            }
            t += step;
            guard += 1;
        }
        return out;
    }

    // monthly（以及任何未知规则）：按自然月推进，日/时分固定取原始开始时间。
    let (_, _, sd, sh, smin, _) = local_parts(start, off_min);
    let mut cursor = start;
    let mut guard = 0;
    while cursor < from && guard < 240 {
        cursor = step_month(cursor, sd, sh, smin, off_min);
        guard += 1;
    }
    while cursor <= to && guard < 480 {
        if cursor + dur >= from {
            out.push(instance(row, cursor));
        }
        cursor = step_month(cursor, sd, sh, smin, off_min);
        guard += 1;
    }
    out
}

/// 托盘「今日日程」角标也走这里：重复展开、隐藏日历、已取消的过滤规则只保留一份。
pub(crate) fn range(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let from = db::i64v(p, "from").filter(|v| *v != 0).unwrap_or(0);
    let to = db::i64v(p, "to").filter(|v| *v != 0).unwrap_or(MAX_TS);
    let rows = db::query(
        conn,
        "SELECT s.*, c.name AS calendar_name, c.color AS calendar_color, \
         c.visible AS calendar_visible, c.is_default AS calendar_default FROM schedule s \
         LEFT JOIN schedule_calendar c ON c.id = s.calendar_id \
         WHERE s.status != ? ORDER BY s.start_at ASC",
        &[json!("取消")],
    )?;

    // 只有按月重复才需要本机时区偏移；日/周是定长毫秒步进。
    let needs_local = rows.iter().any(|r| {
        r.get("recurRule")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty() && s != "daily" && s != "weekly")
            .unwrap_or(false)
    });
    let off_min = if needs_local { local_offset_min(conn) } else { 0 };

    let mut out: Vec<Value> = Vec::new();
    for r in rows.iter() {
        if !calendar_visible(r) {
            continue;
        }
        out.extend(expand(r, from, to, off_min));
    }
    out.sort_by_key(sort_key);
    Ok(Value::Array(out))
}
// ---------------- 日程写操作 ----------------

/// 真正插入日程的部分：不开事务，供项目域「转日程」在外层事务里直接调用。
pub(crate) fn create_raw(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let tx = conn;
    {
        let t = db::now_ms();
        let id = db::uid("sch");
        // 没指定分组就落到默认分组：表单预选之外再兜一层，避免出现不属于任何分组的日程。
        let calendar_id = match db::s(p, "calendarId").filter(|v| !v.is_empty()) {
            Some(v) => json!(v),
            None => match default_calendar(tx)? {
                Some(cal) => cal.get("id").cloned().unwrap_or(Value::Null),
                None => Value::Null,
            },
        };
        db::exec(
            tx,
            "INSERT INTO schedule (id,title,start_at,end_at,all_day,place,calendar_id,remind_min,recur_rule,note,status,created_at,updated_at) \
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
            &[
                json!(id.clone()),
                p.get("title").cloned().unwrap_or(Value::Null),
                p.get("startAt").cloned().unwrap_or(Value::Null),
                p.get("endAt").cloned().unwrap_or(Value::Null),
                json!(if p.get("allDay").map(truthy).unwrap_or(false) { 1 } else { 0 }),
                text_or_null(p.get("place")),
                calendar_id,
                json!(db::i64v(p, "remindMin").unwrap_or(10)),
                text_or_null(p.get("recurRule")),
                text_or_null(p.get("note")),
                match db::s(p, "status") {
                    Some(s) if !s.is_empty() => json!(s),
                    _ => json!("确认"),
                },
                json!(t),
                json!(t),
            ],
        )?;
        Ok(get_one(tx, &id)?.unwrap_or(Value::Null))
    }
}

fn create(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    db::with_tx(conn, |tx| {
        let row = create_raw(tx, p)?;
        let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !id.is_empty() {
            // 日程时间就是任务的截止时间：建完立刻回写，避免先空白一段时间。
            crate::domains::project::sync_schedule_time(tx, &id)?;
        }
        Ok(row)
    })
}

/// 字段一旦出现在入参里就参与更新（null 表示清空），与 `hasOwnProperty` 判定一致。
fn update_raw(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = id_of(p).ok_or_else(|| ApiError::invalid("schedule:update 缺少 id"))?;
    if db::query_one(conn, "SELECT id FROM schedule WHERE id = ?", &[json!(id)])?.is_none() {
        return Err(ApiError::new("SCHEDULE_NOT_FOUND", "日程不存在"));
    }
    const MAP: &[(&str, &str)] = &[
        ("title", "title"),
        ("startAt", "start_at"),
        ("endAt", "end_at"),
        ("place", "place"),
        ("calendarId", "calendar_id"),
        ("remindMin", "remind_min"),
        ("recurRule", "recur_rule"),
        ("note", "note"),
        ("status", "status"),
    ];
    let mut sets: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    for (key, col) in MAP {
        if let Some(v) = p.get(*key) {
            sets.push(format!("{} = ?", col));
            args.push(v.clone());
        }
    }
    if let Some(v) = p.get("allDay") {
        sets.push("all_day = ?".to_string());
        args.push(json!(if truthy(v) { 1 } else { 0 }));
    }
    if sets.is_empty() {
        return Ok(get_one(conn, &id)?.unwrap_or(Value::Null));
    }
    sets.push("updated_at = ?".to_string());
    args.push(json!(db::now_ms()));
    args.push(json!(id));
    db::exec(
        conn,
        &format!("UPDATE schedule SET {} WHERE id = ?", sets.join(", ")),
        &args,
    )?;
    crate::domains::project::sync_schedule_time(conn, &id)?;
    Ok(get_one(conn, &id)?.unwrap_or(Value::Null))
}

fn remove(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = id_of(p).ok_or_else(|| ApiError::invalid("schedule:remove 缺少 id"))?;
    db::with_tx(conn, |tx| {
        // 先解绑再删：删完就查不到 schedule_id 了，待办与项目任务要保留但失去关联。
        crate::domains::project::unlink_schedule(tx, &id)?;
        db::exec(tx, "DELETE FROM schedule WHERE id = ?", &[json!(id)])?;
        Ok(json!(true))
    })
}

/// 冲突检测：返回与 dto 时间重叠的其它日程（忽略 excludeId）。
fn check_conflict(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let from = db::i64v(p, "startAt").ok_or_else(|| ApiError::invalid("缺少 startAt"))?;
    let to = db::i64v(p, "endAt").ok_or_else(|| ApiError::invalid("缺少 endAt"))?;
    let exclude = db::s(p, "excludeId").filter(|v| !v.is_empty());
    let rows = range(conn, &json!({ "from": from, "to": to }))?;
    let mut out: Vec<Value> = Vec::new();
    if let Value::Array(items) = rows {
        for r in items.iter() {
            if let Some(ex) = exclude.as_deref() {
                if r.get("id").and_then(|v| v.as_str()) == Some(ex) {
                    continue;
                }
            }
            let base = db::i64v(r, "startAt").unwrap_or(0);
            let end = db::i64v(r, "endAt").unwrap_or(0);
            let dur = end - base;
            let inst = db::i64v(r, "instanceAt");
            let st = inst.unwrap_or(base);
            let en = st + dur;
            if !(st < to && en > from) {
                continue;
            }
            out.push(json!({
                "id": r.get("id").cloned().unwrap_or(Value::Null),
                "title": r.get("title").cloned().unwrap_or(Value::Null),
                "startAt": st,
                "endAt": if inst.is_some() { st + dur } else { end },
            }));
        }
    }
    Ok(Value::Array(out))
}

// ---------------- 分组 ----------------

fn toggle_calendar(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = id_of(p).ok_or_else(|| ApiError::invalid("schedule:toggleCalendar 缺少 id"))?;
    let visible = p.get("visible").map(truthy).unwrap_or(false);
    db::with_tx(conn, |tx| {
        db::exec(
            tx,
            "UPDATE schedule_calendar SET visible = ? WHERE id = ?",
            &[json!(if visible { 1 } else { 0 }), json!(id)],
        )?;
        calendars(tx)
    })
}

fn create_calendar(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    db::with_tx(conn, |tx| {
        let id = db::uid("cal");
        let max = db::scalar_i64(
            tx,
            "SELECT COALESCE(MAX(sort),-1) AS m FROM schedule_calendar",
            &[],
        )?;
        let sort = max + 1;
        db::exec(
            tx,
            "INSERT INTO schedule_calendar (id,name,color,visible,sort) VALUES (?,?,?,?,?)",
            &[
                json!(id),
                p.get("name").cloned().unwrap_or(Value::Null),
                match db::s(p, "color") {
                    Some(c) if !c.is_empty() => json!(c),
                    _ => json!("#2563eb"),
                },
                json!(1),
                json!(sort),
            ],
        )?;
        calendars(tx)
    })
}

/// 修改分组名称：只改名字；默认分组同样允许改名。
fn update_calendar(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = id_of(p).ok_or_else(|| ApiError::invalid("schedule:updateCalendar 缺少 id"))?;
    let name = db::s(p, "name").unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return Err(ApiError::new("CALENDAR_NAME_REQUIRED", "分组名称不能为空"));
    }
    db::with_tx(conn, |tx| {
        if db::query_one(tx, "SELECT id FROM schedule_calendar WHERE id = ?", &[json!(id)])?
            .is_none()
        {
            return Err(ApiError::new("CALENDAR_NOT_FOUND", "分组不存在"));
        }
        let dup = db::query_one(
            tx,
            "SELECT id FROM schedule_calendar WHERE lower(name) = lower(?) AND id <> ?",
            &[json!(name), json!(id)],
        )?;
        if dup.is_some() {
            return Err(ApiError::new("CALENDAR_NAME_EXISTS", "分组名称已存在"));
        }
        db::exec(
            tx,
            "UPDATE schedule_calendar SET name = ? WHERE id = ?",
            &[json!(name), json!(id)],
        )?;
        calendars(tx)
    })
}

/// 删除分组：分组内的日程迁移到默认分组，不清空；默认分组不允许删除。
fn remove_calendar(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = id_of(p).ok_or_else(|| ApiError::invalid("schedule:removeCalendar 缺少 id"))?;
    db::with_tx(conn, |tx| {
        let row = db::query_one(tx, "SELECT * FROM schedule_calendar WHERE id = ?", &[json!(id)])?;
        let Some(row) = row else {
            return Err(ApiError::new("CALENDAR_NOT_FOUND", "分组不存在"));
        };
        if row.get("isDefault").map(truthy).unwrap_or(false) {
            return Err(ApiError::new("CALENDAR_IS_DEFAULT", "默认分组不能删除"));
        }
        let Some(fallback) = default_calendar(tx)? else {
            return Err(ApiError::new("CALENDAR_DEFAULT_MISSING", "缺少默认分组"));
        };
        let fallback_id = fallback.get("id").cloned().unwrap_or(Value::Null);
        db::exec(
            tx,
            "UPDATE schedule SET calendar_id = ? WHERE calendar_id = ?",
            &[fallback_id, json!(id)],
        )?;
        db::exec(tx, "DELETE FROM schedule_calendar WHERE id = ?", &[json!(id)])?;
        calendars(tx)
    })
}
// ---------------- ICS 导入导出 ----------------

fn ics_date(ts: i64) -> String {
    let days = ts.div_euclid(DAY);
    let rem = ts.rem_euclid(DAY);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        y,
        m,
        d,
        rem / 3_600_000,
        (rem / 60_000) % 60,
        (rem / 1_000) % 60
    )
}

/// ICS 值里的换行会截断字段，按 Electron 版替换成空格。
fn single_line(raw: &str) -> String {
    raw.replace('\r', " ").replace('\n', " ")
}

fn export_ics(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let from = db::i64v(p, "from").filter(|v| *v != 0).unwrap_or(0);
    let to = db::i64v(p, "to")
        .filter(|v| *v != 0)
        .unwrap_or_else(|| db::now_ms() + DAY * 365);
    let rows = range(conn, &json!({ "from": from, "to": to }))?;
    let mut lines: Vec<String> = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//Efficiency Toolkit//ZH".to_string(),
    ];
    if let Value::Array(items) = rows {
        for r in items.iter() {
            // 展开出来的实例不重复导出，只导原始重复日程本身。
            if r.get("occurrence").map(truthy).unwrap_or(false) {
                continue;
            }
            lines.push("BEGIN:VEVENT".to_string());
            lines.push(format!("UID:{}", db::s(r, "id").unwrap_or_default()));
            lines.push(format!(
                "SUMMARY:{}",
                single_line(r.get("title").and_then(|v| v.as_str()).unwrap_or(""))
            ));
            lines.push(format!(
                "DTSTART:{}",
                ics_date(db::i64v(r, "startAt").unwrap_or(0))
            ));
            lines.push(format!(
                "DTEND:{}",
                ics_date(db::i64v(r, "endAt").unwrap_or(0))
            ));
            if let Some(place) = db::s(r, "place").filter(|v| !v.is_empty()) {
                lines.push(format!("LOCATION:{}", single_line(&place)));
            }
            if let Some(note) = db::s(r, "note").filter(|v| !v.is_empty()) {
                lines.push(format!("DESCRIPTION:{}", single_line(&note)));
            }
            match db::s(r, "recurRule").as_deref() {
                Some("daily") => lines.push("RRULE:FREQ=DAILY".to_string()),
                Some("weekly") => lines.push("RRULE:FREQ=WEEKLY".to_string()),
                Some("monthly") => lines.push("RRULE:FREQ=MONTHLY".to_string()),
                _ => {}
            }
            lines.push("END:VEVENT".to_string());
        }
    }
    lines.push("END:VCALENDAR".to_string());
    Ok(json!(lines.join("\r\n")))
}

/// 取 VEVENT 体里某个字段：行首即 key，后接 ':' 或 ';'。
fn pick(body: &str, key: &str) -> Option<String> {
    for raw in body.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(v) = rest
                .strip_prefix(':')
                .or_else(|| rest.strip_prefix(';'))
            {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// 只认 `YYYYMMDDThhmmss` / `...Z`；不带 Z 的按本机时区解释。
fn parse_ics_date(raw: &str, off_min: i64) -> Option<i64> {
    let v = raw.trim();
    let b = v.as_bytes();
    let utc = match b.len() {
        15 => false,
        16 => {
            if b[15] != b'Z' {
                return None;
            }
            true
        }
        _ => return None,
    };
    if b[8] != b'T' {
        return None;
    }
    let digits = |start: usize, len: usize| -> Option<i64> {
        let mut out = 0i64;
        for i in start..start + len {
            let c = b[i];
            if !c.is_ascii_digit() {
                return None;
            }
            out = out * 10 + (c - b'0') as i64;
        }
        Some(out)
    };
    let y = digits(0, 4)?;
    let mo = digits(4, 2)?;
    let d = digits(6, 2)?;
    let hh = digits(9, 2)?;
    let mi = digits(11, 2)?;
    let ss = digits(13, 2)?;
    let off = if utc { 0 } else { off_min };
    Some(monthly_instant(y, mo - 1, d, hh, mi, off) + ss * 1_000)
}

/// 极简 ICS 解析：只取 VEVENT 的 SUMMARY/DTSTART/DTEND/LOCATION/DESCRIPTION。
fn import_ics(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let text = db::s(p, "text").unwrap_or_default();
    let calendar_id = db::s(p, "calendarId").filter(|v| !v.is_empty());
    let off_min = local_offset_min(conn);
    let mut imported = 0i64;
    db::with_tx(conn, |tx| {
        for block in text.split("BEGIN:VEVENT").skip(1) {
            let body = block.split("END:VEVENT").next().unwrap_or("");
            let title = pick(body, "SUMMARY");
            let start = pick(body, "DTSTART").and_then(|v| parse_ics_date(&v, off_min));
            let end = pick(body, "DTEND").and_then(|v| parse_ics_date(&v, off_min));
            let (Some(title), Some(start), Some(end)) = (title, start, end) else {
                continue;
            };
            let t = db::now_ms();
            let id = db::uid("sch");
            let place = match pick(body, "LOCATION") {
                Some(v) => json!(v),
                None => Value::Null,
            };
            let note = match pick(body, "DESCRIPTION") {
                Some(v) => json!(v),
                None => Value::Null,
            };
            let cal = match &calendar_id {
                Some(v) => json!(v),
                None => Value::Null,
            };
            db::exec(
                tx,
                "INSERT INTO schedule (id,title,start_at,end_at,all_day,place,calendar_id,remind_min,recur_rule,note,status,created_at,updated_at) \
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    json!(id),
                    json!(title),
                    json!(start),
                    json!(end),
                    json!(0),
                    place,
                    cal,
                    json!(10),
                    Value::Null,
                    note,
                    json!("确认"),
                    json!(t),
                    json!(t),
                ],
            )?;
            imported += 1;
        }
        Ok(())
    })?;
    Ok(json!({ "imported": imported }))
}

// ---------------- 入口 ----------------

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "range" => range(conn, p),
        "get" => match id_of(p) {
            Some(id) => Ok(get_one(conn, &id)?.unwrap_or(Value::Null)),
            None => Err(ApiError::invalid("schedule:get 缺少 id")),
        },
        "create" => create(conn, p),
        "update" => db::with_tx(conn, |tx| update_raw(tx, p)),
        "remove" => remove(conn, p),
        "checkConflict" => check_conflict(conn, p),
        "calendars" => calendars(conn),
        "toggleCalendar" => toggle_calendar(conn, p),
        "createCalendar" => create_calendar(conn, p),
        "updateCalendar" => update_calendar(conn, p),
        "calendarUsage" => Ok(json!(db::scalar_i64(
            conn,
            "SELECT COUNT(*) AS n FROM schedule WHERE calendar_id = ?",
            &[json!(id_of(p).unwrap_or_default())],
        )?)),
        "removeCalendar" => remove_calendar(conn, p),
        "exportICS" => export_ics(conn, p),
        "importICS" => import_ics(conn, p),
        other => Err(ApiError::not_migrated(&format!("schedule:{}", other))),
    }
}
