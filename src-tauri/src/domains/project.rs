//! 项目计划：把 Agent 提交的计划幂等写进「清单 + 待办 + 子任务」
//! （对齐 electron/services/project.cjs）。项目 = todo_list；计划条目 = todo(source_type='plan')。
use crate::db::{self, ApiError};
use crate::domains::todo;
use rusqlite::Connection;
use serde_json::{json, Value};

const STATUS: [&str; 3] = ["未开始", "进行中", "已完成"];
const PRIORITY: [&str; 3] = ["低", "中", "高"];

fn s_of(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn has(v: &Value, key: &str) -> bool {
    v.get(key).is_some()
}

/// 缺 key 时按标题派生稳定标识（与 Electron 版同一算法：sha1 前 10 位）。
fn stable_key(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return "item".to_string();
    }
    format!("k{}", &sha1_hex(t.as_bytes())[..10])
}

/// dueAt：接受毫秒时间戳或 ISO 字符串。
fn to_ts(v: &Value) -> Result<Option<i64>, ApiError> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::Number(n) => Ok(n.as_i64()),
        Value::String(s) => match parse_iso_ms(s) {
            Some(ms) => Ok(Some(ms)),
            None => Err(ApiError::new("DUE_AT_INVALID", &format!("dueAt 需要毫秒时间戳或 ISO 时间字符串：{}", s))),
        },
        _ => Ok(None),
    }
}

/// 轻量 ISO8601 解析（`YYYY-MM-DDTHH:MM:SS[.mmm][Z|±HH:MM]`），够覆盖 Agent 传入的时间。
fn parse_iso_ms(text: &str) -> Option<i64> {
    let s = text.trim();
    let bytes = s.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let num = |a: usize, b: usize| -> Option<i64> { s.get(a..b)?.parse::<i64>().ok() };
    let y = num(0, 4)?;
    let m = num(5, 7)?;
    let d = num(8, 10)?;
    let hh = num(11, 13)?;
    let mi = num(14, 16)?;
    let ss = num(17, 19)?;
    let mut ms = 0i64;
    let mut off_min = 0i64;
    let mut i = 19;
    if bytes.get(i) == Some(&b'.') {
        let start = i + 1;
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        let frac: String = s[start..end].chars().take(3).collect();
        let mut padded = frac;
        while padded.len() < 3 {
            padded.push('0');
        }
        ms = padded.parse::<i64>().ok()?;
        i = end;
    }
    match bytes.get(i) {
        Some(&b'Z') | Some(&b'z') => off_min = 0,
        Some(&b'+') | Some(&b'-') => {
            let sign = if bytes[i] == b'+' { 1 } else { -1 };
            let oh = num(i + 1, i + 3)?;
            let om = num(i + 4, i + 6)?;
            off_min = sign * (oh * 60 + om);
        }
        _ => {}
    }
    let days = days_from_civil(y, m, d);
    let secs = days * 86400 + hh * 3600 + mi * 60 + ss - off_min * 60;
    Some(secs * 1000 + ms)
}

/// Howard Hinnant 的 days_from_civil：把 (年,月,日) 换算成自 1970-01-01 起的天数。
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 极简 SHA-1（十六进制小写），仅为复刻 Electron 版 stableKey 的取值。
fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 80];
    for chunk in msg.chunks(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, word) in w.iter().enumerate() {
            let (f, k) = if i < 20 {
                ((b & c) | ((!b) & d), 0x5A827999u32)
            } else if i < 40 {
                (b ^ c ^ d, 0x6ED9EBA1)
            } else if i < 60 {
                ((b & c) | (b & d) | (c & d), 0x8F1BBCDC)
            } else {
                (b ^ c ^ d, 0xCA62C1D6)
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{:08x}", x)).collect()
}

struct Item {
    key: String,
    title: String,
    note: Option<Value>,
    status: String,
    done: Option<bool>,
    priority: String,
    due_at: Option<Option<i64>>,
    labels: Option<Value>,
    subtasks: Vec<(String, String, Option<bool>)>,
    has_subtasks: bool,
}

fn normalize_items(input: Option<&Value>) -> Result<Vec<Item>, ApiError> {
    let arr = match input {
        Some(Value::Array(a)) => a,
        _ => return Err(ApiError::new("ITEMS_REQUIRED", "plan.items 必须是数组")),
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<Item> = Vec::new();
    for (i, raw) in arr.iter().enumerate() {
        let title = s_of(raw.get("title"));
        if title.is_empty() {
            return Err(ApiError::new(
                "ITEM_TITLE_REQUIRED",
                &format!("第 {} 条计划缺少 title", i + 1),
            ));
        }
        let key = {
            let k = s_of(raw.get("key"));
            if k.is_empty() { stable_key(&title) } else { k }
        };
        if key.len() > 64 || !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-')) {
            return Err(ApiError::new("ITEM_KEY_INVALID", &format!("item.key 只能包含字母、数字、. _ : -，且不超过 64 位：{}", key)));
        }
        if seen.contains(&key) {
            return Err(ApiError::new("ITEM_KEY_DUPLICATE", &format!("item.key 重复：{}", key)));
        }
        seen.push(key.clone());
        let status = s_of(raw.get("status"));
        if !status.is_empty() && !STATUS.contains(&status.as_str()) {
            return Err(ApiError::new("STATUS_INVALID", &format!("status 只能是 未开始 / 进行中 / 已完成：{}", status)));
        }
        let priority = s_of(raw.get("priority"));
        if !priority.is_empty() && !PRIORITY.contains(&priority.as_str()) {
            return Err(ApiError::new("PRIORITY_INVALID", &format!("priority 只能是 低 / 中 / 高：{}", priority)));
        }
        let mut subtasks: Vec<(String, String, Option<bool>)> = Vec::new();
        let has_subtasks = has(raw, "subtasks");
        if has_subtasks {
            let subs = raw.get("subtasks").and_then(|v| v.as_array()).ok_or_else(|| ApiError::new("SUBTASKS_INVALID", "subtasks 必须是数组"))?;
            let mut sub_seen: Vec<String> = Vec::new();
            for (j, sub) in subs.iter().enumerate() {
                let sub_title = s_of(sub.get("title"));
                if sub_title.is_empty() {
                    return Err(ApiError::new("SUBTASK_TITLE_REQUIRED", &format!("第 {} 条计划的子任务 {} 缺少 title", i + 1, j + 1)));
                }
                let sk = {
                    let k = s_of(sub.get("key"));
                    if k.is_empty() { stable_key(&sub_title) } else { k }
                };
                if sub_seen.contains(&sk) {
                    return Err(ApiError::new("SUBTASK_KEY_DUPLICATE", &format!("子任务 key 重复：{}", sk)));
                }
                sub_seen.push(sk.clone());
                let done = if has(sub, "done") { sub.get("done").and_then(|v| v.as_bool()) } else { None };
                subtasks.push((sk, sub_title, done));
            }
        }
        out.push(Item {
            key,
            title,
            note: if has(raw, "note") { raw.get("note").cloned() } else { None },
            status: status.clone(),
            done: if has(raw, "done") { raw.get("done").and_then(|v| v.as_bool()) } else { None },
            priority,
            due_at: if has(raw, "dueAt") { Some(to_ts(raw.get("dueAt").unwrap_or(&Value::Null))?) } else { None },
            labels: if has(raw, "labels") { raw.get("labels").cloned() } else { None },
            subtasks,
            has_subtasks,
        });
    }
    Ok(out)
}

fn locate(conn: &Connection, input: &Value) -> Result<Option<(Value, Value)>, ApiError> {
    let key = s_of(input.get("key"));
    let name = s_of(input.get("name"));
    if key.is_empty() && name.is_empty() {
        return Err(ApiError::new("PROJECT_REQUIRED", "需要 project.key 或 project.name"));
    }
    let mut plan: Option<Value> = None;
    if !key.is_empty() {
        plan = db::query_one(conn, "SELECT * FROM project_plan WHERE project_key = ?", &[db::arg(Some(key.clone()))])?;
    }
    if plan.is_none() && !name.is_empty() {
        if let Some(list) = todo::find_list_by_name(conn, &name)? {
            let list_id = list.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            plan = db::query_one(conn, "SELECT * FROM project_plan WHERE list_id = ?", &[db::arg(Some(list_id))])?;
        }
    }
    let plan = match plan {
        None => return Ok(None),
        Some(p) => p,
    };
    let list_id = plan.get("listId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let list = match db::query_one(conn, "SELECT * FROM todo_list WHERE id = ?", &[db::arg(Some(list_id))])? {
        None => return Ok(None),
        Some(l) => l,
    };
    if list.get("deletedAt").map(|v| !v.is_null()).unwrap_or(false) {
        return Ok(None);
    }
    Ok(Some((plan, list)))
}

fn ensure_project(conn: &Connection, input: &Value) -> Result<(Value, Value), ApiError> {
    let key = s_of(input.get("key"));
    let name = s_of(input.get("name"));
    if name.is_empty() {
        return Err(ApiError::new("PROJECT_NAME_REQUIRED", "project.name 必填"));
    }
    if name.chars().count() > 80 {
        return Err(ApiError::new("PROJECT_NAME_TOO_LONG", "project.name 不能超过 80 字"));
    }
    let mut plan: Option<Value> = None;
    let mut list: Option<Value> = None;
    if !key.is_empty() {
        plan = db::query_one(conn, "SELECT * FROM project_plan WHERE project_key = ?", &[db::arg(Some(key.clone()))])?;
        if let Some(p) = &plan {
            let list_id = p.get("listId").and_then(|v| v.as_str()).unwrap_or("").to_string();
            list = db::query_one(conn, "SELECT * FROM todo_list WHERE id = ?", &[db::arg(Some(list_id))])?;
            let missing = list.as_ref().map(|l| l.get("deletedAt").map(|v| !v.is_null()).unwrap_or(false)).unwrap_or(true);
            if missing {
                return Err(ApiError::new("PROJECT_NOT_FOUND", &format!("项目绑定的清单已不存在：{}", key)));
            }
        }
    }
    if plan.is_none() {
        if let Some(found) = todo::find_list_by_name(conn, &name)? {
            if found.get("isDefault").map(|v| v.as_bool().unwrap_or_else(|| v.as_i64().unwrap_or(0) != 0)).unwrap_or(false) {
                return Err(ApiError::new("LIST_IS_DEFAULT", "默认清单不能作为 Agent 项目，请给项目起一个独立名称"));
            }
            let list_id = found.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(bound) = db::query_one(conn, "SELECT * FROM project_plan WHERE list_id = ?", &[db::arg(Some(list_id))])? {
                if !key.is_empty() && bound.get("projectKey").and_then(|v| v.as_str()).unwrap_or("") != key {
                    return Err(ApiError::new(
                        "PROJECT_KEY_MISMATCH",
                        &format!("清单「{}」已绑定项目 {}", name, bound.get("projectKey").and_then(|v| v.as_str()).unwrap_or("")),
                    ));
                }
                plan = Some(bound);
            }
            list = Some(found);
        }
    }
    if plan.is_none() {
        let l = match &list {
            Some(l) => l.clone(),
            None => todo::create_list_raw(conn, &json!({ "name": name, "color": input.get("color").cloned().unwrap_or(Value::Null) }))?,
        };
        if l.get("isDefault").map(|v| v.as_bool().unwrap_or_else(|| v.as_i64().unwrap_or(0) != 0)).unwrap_or(false) {
            return Err(ApiError::new("LIST_IS_DEFAULT", "默认清单不能作为 Agent 项目"));
        }
        let final_key = if key.is_empty() {
            format!("auto-{}", &sha1_hex(name.as_bytes())[..12])
        } else {
            key.clone()
        };
        let t = db::now_ms();
        let id = db::uid("plan");
        let repo = {
            let r = s_of(input.get("repoPath"));
            if r.is_empty() { None } else { Some(r) }
        };
        let list_id = l.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        db::exec(
            conn,
            "INSERT INTO project_plan (id,list_id,project_key,repo_path,title,summary,version,revision,source,last_writer,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
            &[
                json!(id),
                json!(list_id),
                json!(final_key),
                db::arg(repo),
                json!(name),
                Value::Null,
                Value::Null,
                json!(1),
                json!("mcp"),
                Value::Null,
                json!(t),
                json!(t),
            ],
        )?;
        plan = db::query_one(conn, "SELECT * FROM project_plan WHERE id = ?", &[json!(id)])?;
        list = Some(l);
    } else if has(input, "repoPath") {
        let p = plan.clone().unwrap();
        let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let r = s_of(input.get("repoPath"));
        db::exec(
            conn,
            "UPDATE project_plan SET repo_path = ? WHERE id = ?",
            &[if r.is_empty() { Value::Null } else { json!(r) }, json!(pid)],
        )?;
        plan = db::query_one(conn, "SELECT * FROM project_plan WHERE id = ?", &[json!(pid)])?;
    }
    Ok((plan.unwrap(), list.unwrap()))
}

fn sync_subtasks(conn: &Connection, todo_id: &str, item: &Item, mode: &str) -> Result<(), ApiError> {
    let prefix = format!("{}:", item.key);
    let mut kept: Vec<String> = Vec::new();
    for (i, (key, title, done)) in item.subtasks.iter().enumerate() {
        let reference = format!("{}{}", prefix, key);
        kept.push(reference.clone());
        let cur = db::query_one(
            conn,
            "SELECT * FROM todo_subtask WHERE todo_id = ? AND source_ref = ?",
            &[json!(todo_id), json!(reference)],
        )?;
        match cur {
            None => {
                db::exec(
                    conn,
                    "INSERT INTO todo_subtask (id,todo_id,title,done,sort,source_ref) VALUES (?,?,?,?,?,?)",
                    &[
                        json!(db::uid("sub")),
                        json!(todo_id),
                        json!(title),
                        json!(if done.unwrap_or(false) { 1 } else { 0 }),
                        json!(i as i64),
                        json!(reference),
                    ],
                )?;
            }
            Some(c) => {
                let cur_done = c.get("done").and_then(|v| v.as_i64()).unwrap_or(0) != 0;
                let next_done = done.unwrap_or(cur_done);
                let cid = c.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                db::exec(
                    conn,
                    "UPDATE todo_subtask SET title = ?, done = ?, sort = ? WHERE id = ?",
                    &[json!(title), json!(if next_done { 1 } else { 0 }), json!(i as i64), json!(cid)],
                )?;
            }
        }
    }
    if mode == "replace" {
        let rows = db::query(
            conn,
            "SELECT * FROM todo_subtask WHERE todo_id = ? AND source_ref LIKE ?",
            &[json!(todo_id), json!(format!("{}%", prefix))],
        )?;
        for row in rows {
            let reference = row.get("sourceRef").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if !kept.contains(&reference) {
                let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                db::exec(conn, "DELETE FROM todo_subtask WHERE id = ?", &[json!(id)])?;
            }
        }
    }
    Ok(())
}

fn write_plan(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let plan_input = dto.get("plan").cloned().unwrap_or_else(|| json!({}));
    let items = normalize_items(plan_input.get("items"))?;
    let mode = if dto.get("mode").and_then(|v| v.as_str()) == Some("replace") { "replace" } else { "merge" };
    let project_input = dto.get("project").cloned().unwrap_or_else(|| json!({}));

    let mut completed: Vec<String> = Vec::new();
    let mut deleted: Vec<String> = Vec::new();

    let (plan, list, created, updated) = db::with_tx(conn, |c| {
        let (plan, list) = ensure_project(c, &project_input)?;
        let plan_key = plan.get("projectKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let prefix = format!("{}:", plan_key);
        let list_id = list.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut kept: Vec<String> = Vec::new();
        let mut created = 0i64;
        let mut updated = 0i64;
        let mut completed: Vec<String> = Vec::new();
        let mut deleted: Vec<String> = Vec::new();

        for (index, item) in items.iter().enumerate() {
            let reference = format!("{}{}", prefix, item.key);
            kept.push(reference.clone());
            let exists = db::query_one(
                c,
                "SELECT * FROM todo WHERE list_id = ? AND source_type = 'plan' AND source_ref = ?",
                &[json!(list_id), json!(reference)],
            )?;
            let mut fields = json!({ "title": item.title, "sort": index as i64 });
            if let Some(note) = &item.note {
                fields["note"] = note.clone();
            }
            if !item.priority.is_empty() {
                fields["priority"] = json!(item.priority);
            }
            if let Some(due) = &item.due_at {
                fields["dueAt"] = due.map(|v| json!(v)).unwrap_or(Value::Null);
            }
            if let Some(labels) = &item.labels {
                fields["labels"] = labels.clone();
            }
            if !item.status.is_empty() {
                fields["status"] = json!(item.status);
            } else if let Some(done) = item.done {
                fields["status"] = json!(if done { "已完成" } else { "未开始" });
            }

            let (todo_id, status, was_status) = match exists {
                None => {
                    fields["listId"] = json!(list_id);
                    fields["sourceType"] = json!("plan");
                    fields["sourceRef"] = json!(reference);
                    let row = todo::create_raw(c, &fields)?;
                    created += 1;
                    let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let st = row.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    (id, st, String::new())
                }
                Some(row) => {
                    let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    fields["id"] = json!(id);
                    let st_old = row.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let updated_row = todo::update_raw(c, &fields)?;
                    updated += 1;
                    let st = updated_row.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    (id, st, st_old)
                }
            };
            if status == "已完成" && was_status != "已完成" {
                completed.push(todo_id.clone());
            }
            if item.has_subtasks {
                sync_subtasks(c, &todo_id, item, mode)?;
            }
        }

        if mode == "replace" && !items.is_empty() {
            let rows = db::query(
                c,
                "SELECT * FROM todo WHERE list_id = ? AND source_type = 'plan' AND source_ref LIKE ? AND status <> '已完成' AND focus_seconds = 0 AND schedule_id IS NULL",
                &[json!(list_id), json!(format!("{}%", prefix))],
            )?;
            for row in rows {
                let reference = row.get("sourceRef").and_then(|v| v.as_str()).unwrap_or("").to_string();
                if kept.contains(&reference) {
                    continue;
                }
                let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                db::exec(c, "DELETE FROM todo WHERE id = ?", &[json!(id)])?;
                deleted.push(id);
            }
        }

        let next_title = if has(&plan_input, "title") { json!(opt_text(&plan_input, "title")) } else { plan.get("title").cloned().unwrap_or(Value::Null) };
        let next_summary = if has(&plan_input, "summary") { json!(opt_text(&plan_input, "summary")) } else { plan.get("summary").cloned().unwrap_or(Value::Null) };
        let next_version = if has(&plan_input, "version") { json!(opt_text(&plan_input, "version")) } else { plan.get("version").cloned().unwrap_or(Value::Null) };
        let repo_path = if has(&project_input, "repoPath") {
            json!(opt_text(&project_input, "repoPath"))
        } else {
            plan.get("repoPath").cloned().unwrap_or(Value::Null)
        };
        let pid = plan.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        db::exec(
            c,
            "UPDATE project_plan SET title = ?, summary = ?, version = ?, repo_path = ?, revision = revision + 1, last_writer = ?, updated_at = ? WHERE id = ?",
            &[next_title, next_summary, next_version, repo_path, json!("mcp"), json!(db::now_ms()), json!(pid)],
        )?;
        let fresh = db::query_one(c, "SELECT * FROM project_plan WHERE id = ?", &[json!(pid)])?
            .ok_or_else(|| ApiError::not_found("project_plan"))?;
        Ok((fresh, list, created, updated))
    })?;

    let _ = &mut completed;
    let out = {
        let list_id = list.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let list_row = db::query_one(conn, "SELECT * FROM todo_list WHERE id = ?", &[json!(list_id)])?;
        let name = list_row.as_ref().and_then(|l| l.get("name").and_then(|v| v.as_str())).unwrap_or("").to_string();
        let plan_key = plan.get("projectKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let title = plan.get("title").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(|| name.clone());
        json!({
            "project": {
                "key": plan_key,
                "name": name,
                "listId": list_id,
                "repoPath": plan.get("repoPath").cloned().unwrap_or(Value::Null)
            },
            "plan": {
                "title": title,
                "summary": plan.get("summary").cloned().unwrap_or(Value::Null),
                "version": plan.get("version").cloned().unwrap_or(Value::Null),
                "revision": plan.get("revision").cloned().unwrap_or(Value::Null),
                "updatedAt": plan.get("updatedAt").cloned().unwrap_or(Value::Null)
            },
            "mode": mode,
            "counts": {
                "items": items.len(),
                "created": created,
                "updated": updated,
                "removed": deleted.len()
            }
        })
    };
    Ok(out)
}

fn opt_text(v: &Value, key: &str) -> Value {
    let t = s_of(v.get(key));
    if t.is_empty() { Value::Null } else { json!(t) }
}

fn read_plan(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let project_input = dto.get("project").cloned().unwrap_or_else(|| json!({}));
    let (plan, list) = locate(conn, &project_input)?
        .ok_or_else(|| ApiError::new("PROJECT_NOT_FOUND", "找不到对应的 Agent 项目"))?;
    let plan_key = plan.get("projectKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let list_id = list.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let rows = db::query(
        conn,
        "SELECT * FROM todo WHERE list_id = ? AND source_type = 'plan' ORDER BY sort ASC, created_at ASC",
        &[json!(list_id)],
    )?;
    let subs = if rows.is_empty() {
        Vec::new()
    } else {
        let marks = vec!["?"; rows.len()].join(",");
        let args: Vec<Value> = rows.iter().map(|r| r.get("id").cloned().unwrap_or(Value::Null)).collect();
        db::query(
            conn,
            &format!("SELECT * FROM todo_subtask WHERE todo_id IN ({}) AND source_ref IS NOT NULL ORDER BY sort ASC", marks),
            &args,
        )?
    };
    let mut items: Vec<Value> = Vec::new();
    let mut total = 0i64;
    let mut done = 0i64;
    let mut in_progress = 0i64;
    for r in &rows {
        let reference = r.get("sourceRef").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let key = if reference.starts_with(&format!("{}:", plan_key)) {
            reference[plan_key.len() + 1..].to_string()
        } else if reference.is_empty() {
            r.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string()
        } else {
            reference.clone()
        };
        let status = r.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let todo_id = r.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut item_subs: Vec<Value> = Vec::new();
        for sub in &subs {
            if sub.get("todoId").and_then(|v| v.as_str()) != Some(todo_id.as_str()) {
                continue;
            }
            let sub_ref = sub.get("sourceRef").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let sub_key = if sub_ref.starts_with(&format!("{}:", key)) {
                sub_ref[key.len() + 1..].to_string()
            } else if sub_ref.is_empty() {
                sub.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string()
            } else {
                sub_ref.clone()
            };
            item_subs.push(json!({
                "key": sub_key,
                "title": sub.get("title").cloned().unwrap_or(Value::Null),
                "done": sub.get("done").and_then(|v| v.as_i64()).unwrap_or(0) != 0,
                "id": sub.get("id").cloned().unwrap_or(Value::Null)
            }));
        }
        total += 1;
        if status == "已完成" {
            done += 1;
        }
        if status == "进行中" {
            in_progress += 1;
        }
        items.push(json!({
            "key": key,
            "todoId": todo_id,
            "title": r.get("title").cloned().unwrap_or(Value::Null),
            "note": r.get("note").cloned().unwrap_or(Value::Null),
            "status": status,
            "done": status == "已完成",
            "priority": r.get("priority").cloned().unwrap_or(Value::Null),
            "dueAt": r.get("dueAt").cloned().unwrap_or(Value::Null),
            "labels": r.get("labels").cloned().unwrap_or_else(|| json!([])),
            "subtasks": item_subs
        }));
    }
    let list_name = list.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let plan_title = plan.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| list_name.clone());
    Ok(json!({
        "project": { "key": plan_key, "name": list_name, "listId": list_id, "repoPath": plan.get("repoPath").cloned().unwrap_or(Value::Null) },
        "plan": {
            "title": plan_title,
            "summary": plan.get("summary").cloned().unwrap_or(Value::Null),
            "version": plan.get("version").cloned().unwrap_or(Value::Null),
            "revision": plan.get("revision").cloned().unwrap_or(Value::Null),
            "updatedAt": plan.get("updatedAt").cloned().unwrap_or(Value::Null),
            "lastWriter": plan.get("lastWriter").cloned().unwrap_or(Value::Null)
        },
        "stats": { "total": total, "done": done, "inProgress": in_progress, "pending": total - done },
        "items": items
    }))
}

fn update_plan_item(conn: &Connection, dto: &Value) -> Result<Value, ApiError> {
    let project_input = dto.get("project").cloned().unwrap_or_else(|| json!({}));
    let (plan, list) = locate(conn, &project_input)?
        .ok_or_else(|| ApiError::new("PROJECT_NOT_FOUND", "找不到对应的 Agent 项目"))?;
    let key = s_of(dto.get("key"));
    if key.is_empty() {
        return Err(ApiError::new("ITEM_KEY_REQUIRED", "需要 item.key"));
    }
    let plan_key = plan.get("projectKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let list_id = list.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let reference = format!("{}:{}", plan_key, key);
    let row = db::query_one(
        conn,
        "SELECT * FROM todo WHERE list_id = ? AND source_type = 'plan' AND source_ref = ?",
        &[json!(list_id), json!(reference)],
    )?
    .ok_or_else(|| ApiError::new("ITEM_NOT_FOUND", &format!("找不到计划条目：{}", key)))?;
    if let Some(st) = dto.get("status").and_then(|v| v.as_str()) {
        if !STATUS.contains(&st) {
            return Err(ApiError::new("STATUS_INVALID", "status 只能是 未开始 / 进行中 / 已完成"));
        }
    }
    if let Some(pr) = dto.get("priority").and_then(|v| v.as_str()) {
        if !PRIORITY.contains(&pr) {
            return Err(ApiError::new("PRIORITY_INVALID", "priority 只能是 低 / 中 / 高"));
        }
    }
    let todo_id = row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let old_status = row.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();

    let (updated, completed_id) = db::with_tx(conn, |c| {
        let mut fields = json!({ "id": todo_id });
        if let Some(st) = dto.get("status").and_then(|v| v.as_str()) {
            fields["status"] = json!(st);
        } else if let Some(done) = dto.get("done").and_then(|v| v.as_bool()) {
            fields["status"] = json!(if done { "已完成" } else { "未开始" });
        }
        if has(dto, "note") {
            fields["note"] = dto.get("note").cloned().unwrap_or(Value::Null);
        }
        if let Some(pr) = dto.get("priority").and_then(|v| v.as_str()) {
            fields["priority"] = json!(pr);
        }
        if has(dto, "dueAt") {
            fields["dueAt"] = to_ts(dto.get("dueAt").unwrap_or(&Value::Null))?.map(|v| json!(v)).unwrap_or(Value::Null);
        }
        let updated = todo::update_raw(c, &fields)?;
        let new_status = updated.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let completed_id = if new_status == "已完成" && old_status != "已完成" {
            Some(updated.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string())
        } else {
            None
        };

        if let Some(sub) = dto.get("subtask") {
            let sub_key = {
                let k = s_of(sub.get("key"));
                if k.is_empty() { stable_key(&s_of(sub.get("title"))) } else { k }
            };
            let sub_ref = format!("{}:{}", key, sub_key);
            let cur = db::query_one(
                c,
                "SELECT * FROM todo_subtask WHERE todo_id = ? AND source_ref = ?",
                &[json!(todo_id), json!(sub_ref)],
            )?;
            match cur {
                None => {
                    let title = s_of(sub.get("title"));
                    if title.is_empty() {
                        return Err(ApiError::new("SUBTASK_NOT_FOUND", &format!("子任务不存在且没有 title，无法新建：{}", sub_key)));
                    }
                    db::exec(
                        c,
                        "INSERT INTO todo_subtask (id,todo_id,title,done,sort,source_ref) VALUES (?,?,?,?,?,?)",
                        &[
                            json!(db::uid("sub")),
                            json!(todo_id),
                            json!(title),
                            json!(if sub.get("done").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                            json!(999),
                            json!(sub_ref),
                        ],
                    )?;
                }
                Some(c_row) => {
                    let cur_title = c_row.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let cur_done = c_row.get("done").and_then(|v| v.as_i64()).unwrap_or(0) != 0;
                    let title = {
                        let t = s_of(sub.get("title"));
                        if t.is_empty() { cur_title } else { t }
                    };
                    let done = sub.get("done").and_then(|v| v.as_bool()).unwrap_or(cur_done);
                    let cid = c_row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    db::exec(
                        c,
                        "UPDATE todo_subtask SET title = ?, done = ? WHERE id = ?",
                        &[json!(title), json!(if done { 1 } else { 0 }), json!(cid)],
                    )?;
                }
            }
        }
        let pid = plan.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        db::exec(c, "UPDATE project_plan SET updated_at = ? WHERE id = ?", &[json!(db::now_ms()), json!(pid)])?;
        Ok((updated, completed_id))
    })?;
    if let Some(id) = completed_id {
        let _ = todo::close_pomodoro_for_task(conn, &id);
    }
    let list_row = db::query_one(conn, "SELECT * FROM todo_list WHERE id = ?", &[json!(list_id)])?;
    let name = list_row.as_ref().and_then(|l| l.get("name").and_then(|v| v.as_str())).unwrap_or("").to_string();
    let status = updated.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
    Ok(json!({
        "project": { "key": plan_key, "name": name, "listId": list_id },
        "item": {
            "key": key,
            "todoId": updated.get("id").cloned().unwrap_or(Value::Null),
            "title": updated.get("title").cloned().unwrap_or(Value::Null),
            "status": status,
            "done": status == "已完成",
            "priority": updated.get("priority").cloned().unwrap_or(Value::Null),
            "dueAt": updated.get("dueAt").cloned().unwrap_or(Value::Null),
            "note": updated.get("note").cloned().unwrap_or(Value::Null)
        }
    }))
}

fn plan_meta(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let list_id = p
        .as_str()
        .map(|s| s.to_string())
        .or_else(|| p.get("listId").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    let plan = match db::query_one(conn, "SELECT * FROM project_plan WHERE list_id = ?", &[json!(list_id)])? {
        None => return Ok(Value::Null),
        Some(p) => p,
    };
    let plan_list_id = plan.get("listId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let list = db::query_one(conn, "SELECT * FROM todo_list WHERE id = ?", &[json!(plan_list_id)])?;
    let rows = db::query(
        conn,
        "SELECT status FROM todo WHERE list_id = ? AND source_type = 'plan'",
        &[json!(plan_list_id)],
    )?;
    let total = rows.len() as i64;
    let done = rows
        .iter()
        .filter(|r| r.get("status").and_then(|v| v.as_str()) == Some("已完成"))
        .count() as i64;
    let list_name = list.as_ref().and_then(|l| l.get("name").and_then(|v| v.as_str())).unwrap_or("").to_string();
    let title = plan.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or(list_name);
    Ok(json!({
        "listId": plan_list_id,
        "projectKey": plan.get("projectKey").cloned().unwrap_or(Value::Null),
        "title": title,
        "summary": plan.get("summary").cloned().unwrap_or(Value::Null),
        "version": plan.get("version").cloned().unwrap_or(Value::Null),
        "revision": plan.get("revision").cloned().unwrap_or(Value::Null),
        "updatedAt": plan.get("updatedAt").cloned().unwrap_or(Value::Null),
        "source": plan.get("source").cloned().unwrap_or(Value::Null),
        "lastWriter": plan.get("lastWriter").cloned().unwrap_or(Value::Null),
        "repoPath": plan.get("repoPath").cloned().unwrap_or(Value::Null),
        "total": total,
        "done": done
    }))
}

fn list_plans(conn: &Connection) -> Result<Value, ApiError> {
    let rows = db::query(
        conn,
        "SELECT p.*, l.name AS list_name FROM project_plan p LEFT JOIN todo_list l ON l.id = p.list_id WHERE l.deleted_at IS NULL ORDER BY p.updated_at DESC",
        &[],
    )?;
    let mut out: Vec<Value> = Vec::new();
    for p in rows {
        let list_id = p.get("listId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let counts = db::query(
            conn,
            "SELECT status, COUNT(*) AS n FROM todo WHERE list_id = ? AND source_type = 'plan' GROUP BY status",
            &[json!(list_id)],
        )?;
        let mut total = 0i64;
        let mut done = 0i64;
        for c in counts {
            let n = c.get("n").and_then(|v| v.as_i64()).unwrap_or(0);
            total += n;
            if c.get("status").and_then(|v| v.as_str()) == Some("已完成") {
                done += n;
            }
        }
        let list_name = p.get("listName").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let title = p.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| list_name.clone());
        out.push(json!({
            "projectKey": p.get("projectKey").cloned().unwrap_or(Value::Null),
            "listId": list_id,
            "name": list_name,
            "title": title,
            "summary": p.get("summary").cloned().unwrap_or(Value::Null),
            "version": p.get("version").cloned().unwrap_or(Value::Null),
            "revision": p.get("revision").cloned().unwrap_or(Value::Null),
            "updatedAt": p.get("updatedAt").cloned().unwrap_or(Value::Null),
            "repoPath": p.get("repoPath").cloned().unwrap_or(Value::Null),
            "total": total,
            "done": done
        }));
    }
    Ok(Value::Array(out))
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "writePlan" => write_plan(conn, p),
        "readPlan" => read_plan(conn, p),
        "updatePlanItem" => update_plan_item(conn, p),
        "planMeta" => plan_meta(conn, p),
        "listPlans" => list_plans(conn),
        other => Err(ApiError::not_migrated(&format!("project:{}", other))),
    }
}
