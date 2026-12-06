//! 项目计划：把 Agent 提交的计划幂等写进「清单 + 待办 + 子任务」
//! （对齐 electron/services/project.cjs）。项目 = todo_list；计划条目 = todo(source_type='plan')。
use crate::db::{self, ApiError};
use crate::domains::schedule;
use crate::domains::todo;
use rusqlite::Connection;
use serde_json::{json, Value};

const STATUS: [&str; 3] = ["未开始", "进行中", "已完成"];
/// 项目自身的优先级仍是低/中/高；项目任务与待办已改成「重要 × 紧急」四象限，见 todo::QUADRANTS
const PROJECT_PRIORITY: [&str; 3] = ["低", "中", "高"];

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
        if !priority.is_empty() && todo::normalize_priority(&priority).is_none() {
            return Err(ApiError::new("PRIORITY_INVALID", &format!("priority 只能是 紧急且重要 / 重要不紧急 / 紧急不重要 / 不紧急不重要：{}", priority)));
        }
        // 落库前归一化：MCP 旧客户端传「高/中/低」也能写进四象限口径
        let priority = if priority.is_empty() { priority } else { todo::normalize_priority(&priority).unwrap_or("").to_string() };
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
                let cur_done = db::boolv(&c, "done").unwrap_or(false);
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
                "done": db::boolv(&sub, "done").unwrap_or(false),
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
        if todo::normalize_priority(pr).is_none() {
            return Err(ApiError::new("PRIORITY_INVALID", "priority 只能是 紧急且重要 / 重要不紧急 / 紧急不重要 / 不紧急不重要"));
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
            let q = todo::normalize_priority(pr).ok_or_else(|| {
                ApiError::new("PRIORITY_INVALID", "priority 只能是 紧急且重要 / 重要不紧急 / 紧急不重要 / 不紧急不重要")
            })?;
            fields["priority"] = json!(q);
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
                    let cur_done = db::boolv(&c_row, "done").unwrap_or(false);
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

// ===================== 项目与项目任务（对齐 WorkStation） =====================
// 项目 = project 表；项目任务 = project_task 表，可选地关联一条待办（todo_id）与一条日程（schedule_id）。
// 同步与主写入放在同一个事务里完成：最后写入方为准，不做跨事务补偿。

const PROJECT_STATUS: [&str; 4] = ["规划中", "进行中", "暂停", "已完成"];
const TASK_STATUS: [&str; 5] = ["待办", "进行中", "已阻塞", "已完成", "已取消"];

fn pick_one(v: Option<&Value>, allowed: &[&str], default: &str, label: &str) -> Result<String, ApiError> {
    let raw = s_of(v);
    if raw.is_empty() {
        return Ok(default.to_string());
    }
    if !allowed.contains(&raw.as_str()) {
        return Err(ApiError::invalid(format!("{}只能是 {}", label, allowed.join(" / "))));
    }
    Ok(raw)
}

/// 项目任务与待办的优先级是四象限；空值取默认，旧口径（高/中/低）自动归一化，陌生值报错。
fn pick_quadrant(v: Option<&Value>, label: &str) -> Result<&'static str, ApiError> {
    let raw = s_of(v);
    if raw.is_empty() {
        return Ok(todo::DEFAULT_PRIORITY);
    }
    todo::normalize_priority(&raw).ok_or_else(|| {
        ApiError::new(
            "PRIORITY_INVALID",
            format!("{}只能是 紧急且重要 / 重要不紧急 / 紧急不重要 / 不紧急不重要：{}", label, raw),
        )
    })
}

/// 项目进度：auto = 已完成 ÷（总数 − 已取消）四舍五入；manual 取用户设定（0-100）。
fn progress_of(total: i64, done: i64, canceled: i64, mode: &str, manual: Option<i64>) -> i64 {
    if mode == "manual" {
        return manual.unwrap_or(0).clamp(0, 100);
    }
    let denom = total - canceled;
    if denom <= 0 {
        return 0;
    }
    ((done as f64) * 100.0 / (denom as f64)).round() as i64
}

#[derive(Default, Clone)]
struct Counts {
    total: i64,
    overdue: i64,
    todo: i64,
    doing: i64,
    blocked: i64,
    done: i64,
    canceled: i64,
}

fn counts_of(conn: &Connection, only: Option<&str>) -> Result<std::collections::HashMap<String, Counts>, ApiError> {
    let rows = match only {
        Some(id) => db::query(
            conn,
            "SELECT project_id, status, COUNT(*) AS n FROM project_task WHERE project_id = ? GROUP BY project_id, status",
            &[json!(id)],
        )?,
        None => db::query(conn, "SELECT project_id, status, COUNT(*) AS n FROM project_task GROUP BY project_id, status", &[])?,
    };
    let mut out: std::collections::HashMap<String, Counts> = std::collections::HashMap::new();
    for row in rows {
        let pid = row.get("projectId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let n = row.get("n").and_then(|v| v.as_i64()).unwrap_or(0);
        let status = row.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let entry = out.entry(pid).or_default();
        entry.total += n;
        match status {
            "待办" => entry.todo += n,
            "进行中" => entry.doing += n,
            "已阻塞" => entry.blocked += n,
            "已完成" => entry.done += n,
            "已取消" => entry.canceled += n,
            _ => {}
        }
    }
    // 逾期数单独聚合：按状态分组算不出「整项目逾期合计」，这里再查一次（每组一次，不计入上面的循环）
    let now = db::now_ms();
    let overdue_sql = "SELECT project_id, COUNT(*) AS n FROM project_task \
         WHERE due_at IS NOT NULL AND due_at < ? AND status NOT IN ('已完成','已取消')";
    let overdue_rows = match only {
        Some(id) => db::query(
            conn,
            &format!("{} AND project_id = ? GROUP BY project_id", overdue_sql),
            &[json!(now), json!(id)],
        )?,
        None => db::query(conn, &format!("{} GROUP BY project_id", overdue_sql), &[json!(now)])?,
    };
    for row in overdue_rows {
        let pid = row.get("projectId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let n = row.get("n").and_then(|v| v.as_i64()).unwrap_or(0);
        out.entry(pid).or_default().overdue = n;
    }
    Ok(out)
}

fn with_counts(row: &Value, c: &Counts) -> Value {
    let mode = row.get("progressMode").and_then(|v| v.as_str()).unwrap_or("auto");
    let manual = row.get("progressManual").and_then(|v| v.as_i64());
    let mut obj = row.as_object().cloned().unwrap_or_default();
    obj.insert("taskCount".to_string(), json!(c.total));
    obj.insert("todoCount".to_string(), json!(c.todo));
    obj.insert("doingCount".to_string(), json!(c.doing));
    obj.insert("blockedCount".to_string(), json!(c.blocked));
    obj.insert("doneCount".to_string(), json!(c.done));
    obj.insert("canceledCount".to_string(), json!(c.canceled));
    obj.insert("overdueCount".to_string(), json!(c.overdue));
    obj.insert("progress".to_string(), json!(progress_of(c.total, c.done, c.canceled, mode, manual)));
    Value::Object(obj)
}

fn list_projects(conn: &Connection, include_archived: bool) -> Result<Value, ApiError> {
    let rows = db::query(
        conn,
        "SELECT * FROM project WHERE (? = 1 OR archived_at IS NULL) \
         ORDER BY archived_at IS NOT NULL, sort ASC, created_at DESC",
        &[json!(if include_archived { 1 } else { 0 })],
    )?;
    let counts = counts_of(conn, None)?;
    // 卡片要展示专注统计：一次按项目聚合，避免逐个项目查三遍
    let since = db::now_ms() - 7 * 86_400_000;
    let week_start = db::scalar_i64(
        conn,
        "SELECT CAST((julianday('now','localtime','start of day', \
            '-' || ((strftime('%w','now','localtime') + 6) % 7) || ' days') - 2440587.5) * 86400000 AS INTEGER)",
        &[],
    )
    .unwrap_or(0);
    let focus_rows = db::query(
        conn,
        "SELECT pt.project_id AS pid, \
            COALESCE(SUM(ps.actual_min), 0) AS total, \
            COALESCE(SUM(CASE WHEN ps.started_at >= ? THEN ps.actual_min ELSE 0 END), 0) AS week, \
            COALESCE(SUM(CASE WHEN ps.started_at >= ? THEN ps.actual_min ELSE 0 END), 0) AS seven \
         FROM pomodoro_session ps JOIN project_task pt ON pt.todo_id = ps.task_id \
         GROUP BY pt.project_id",
        &[json!(week_start), json!(since)],
    )?;
    let mut focus: std::collections::HashMap<String, (i64, i64, i64)> = std::collections::HashMap::new();
    for row in &focus_rows {
        let pid = s_of(row.get("pid"));
        if pid.is_empty() {
            continue;
        }
        focus.insert(
            pid,
            (
                db::i64v(row, "week").unwrap_or(0),
                db::i64v(row, "seven").unwrap_or(0),
                db::i64v(row, "total").unwrap_or(0),
            ),
        );
    }
    // 本周完成数：项目卡摘要用，按完成时间落在本周一之后统计
    let week_done_rows = db::query(
        conn,
        "SELECT project_id, COUNT(*) AS n FROM project_task \
         WHERE status = '已完成' AND completed_at IS NOT NULL AND completed_at >= ? \
         GROUP BY project_id",
        &[json!(week_start)],
    )?;
    let mut week_done: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for row in &week_done_rows {
        let pid = s_of(row.get("pid"));
        if !pid.is_empty() {
            week_done.insert(pid, db::i64v(row, "n").unwrap_or(0));
        }
    }
    let zero = Counts::default();
    let items: Vec<Value> = rows
        .iter()
        .map(|row| {
            let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let mut item = with_counts(row, counts.get(id).unwrap_or(&zero));
            if let Some(obj) = item.as_object_mut() {
                obj.insert("weekDone".to_string(), json!(week_done.get(id).copied().unwrap_or(0)));
            }
            if let (Some((week, seven, total)), Some(obj)) = (focus.get(id), item.as_object_mut()) {
                obj.insert("focusWeek".to_string(), json!(week));
                obj.insert("focusMinutes".to_string(), json!(seven));
                obj.insert("focusTotal".to_string(), json!(total));
            }
            item
        })
        .collect();
    Ok(json!({ "items": items }))
}

// --------------------------- 标签 ---------------------------

/// 一次查出多个任务的标签，避免逐行查询。返回 task_id -> [{id,name,color}]
fn tag_map(conn: &Connection, task_ids: &[String]) -> Result<std::collections::HashMap<String, Vec<Value>>, ApiError> {
    let mut out: std::collections::HashMap<String, Vec<Value>> = std::collections::HashMap::new();
    if task_ids.is_empty() {
        return Ok(out);
    }
    let marks = vec!["?"; task_ids.len()].join(",");
    let sql = format!(
        "SELECT l.task_id AS task_id, t.id AS id, t.name AS name, t.color AS color \
         FROM project_task_tag l JOIN project_tag t ON t.id = l.tag_id \
         WHERE l.task_id IN ({}) ORDER BY t.name ASC",
        marks
    );
    let args: Vec<Value> = task_ids.iter().map(|id| json!(id)).collect();
    for row in db::query(conn, &sql, &args)? {
        let task_id = s_of(row.get("taskId"));
        out.entry(task_id).or_default().push(json!({
            "id": row.get("id").cloned().unwrap_or(Value::Null),
            "name": row.get("name").cloned().unwrap_or(Value::Null),
            "color": row.get("color").cloned().unwrap_or(Value::Null),
        }));
    }
    Ok(out)
}

/// 把标签挂到行上（原地改），供 tasks_of / board 复用
fn attach_tags(conn: &Connection, rows: &mut [Value]) -> Result<(), ApiError> {
    let ids: Vec<String> = rows
        .iter()
        .map(|r| s_of(r.get("id")))
        .filter(|id| !id.is_empty())
        .collect();
    let map = tag_map(conn, &ids)?;
    for row in rows.iter_mut() {
        let id = s_of(row.get("id"));
        let tags = map.get(&id).cloned().unwrap_or_default();
        if let Some(obj) = row.as_object_mut() {
            obj.insert("tags".to_string(), json!(tags));
        }
    }
    Ok(())
}

/// 整体替换某任务的标签集合；tagIds 为空则清空
fn set_task_tags(conn: &Connection, task_id: &str, tag_ids: &[String]) -> Result<(), ApiError> {
    db::exec(conn, "DELETE FROM project_task_tag WHERE task_id = ?", &[json!(task_id)])?;
    for tag_id in tag_ids {
        if tag_id.is_empty() {
            continue;
        }
        db::exec(
            conn,
            "INSERT OR IGNORE INTO project_task_tag (task_id, tag_id) VALUES (?,?)",
            &[json!(task_id), json!(tag_id)],
        )?;
    }
    Ok(())
}

fn task_tag_ids(p: &Value, key: &str) -> Option<Vec<String>> {
    p.get(key).and_then(|v| v.as_array()).map(|arr| {
        arr.iter()
            .filter_map(|x| x.as_str())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect()
    })
}

fn list_tags(conn: &Connection) -> Result<Value, ApiError> {
    let rows = db::query(
        conn,
        "SELECT t.id, t.name, t.color, t.created_at, \
         (SELECT COUNT(*) FROM project_task_tag l WHERE l.tag_id = t.id) AS task_count \
         FROM project_tag t ORDER BY t.name ASC",
        &[],
    )?;
    Ok(json!({ "items": rows }))
}

fn create_tag(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let name = s_of(p.get("name"));
    if name.is_empty() {
        return Err(ApiError::invalid("标签名不能为空"));
    }
    if let Some(existing) =
        db::query_one(conn, "SELECT * FROM project_tag WHERE name = ?", &[json!(name.clone())])?
    {
        return Ok(json!({ "tag": existing, "created": false }));
    }
    let id = db::uid("tag");
    let t = db::now_ms();
    db::exec(
        conn,
        "INSERT INTO project_tag (id,name,color,created_at) VALUES (?,?,?,?)",
        &[json!(id.clone()), json!(name), db::arg(db::s(p, "color")), json!(t)],
    )?;
    let row = db::query_one(conn, "SELECT * FROM project_tag WHERE id = ?", &[json!(id)])?
        .ok_or_else(|| ApiError::msg("标签写入后读不到"))?;
    Ok(json!({ "tag": row, "created": true }))
}

fn update_tag(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    if id.is_empty() {
        return Err(ApiError::invalid("缺少标签 id"));
    }
    let existing = db::query_one(conn, "SELECT * FROM project_tag WHERE id = ?", &[json!(id.clone())])?
        .ok_or_else(|| ApiError::msg("标签不存在"))?;
    let name = if p.get("name").is_some() {
        let n = s_of(p.get("name"));
        if n.is_empty() {
            return Err(ApiError::invalid("标签名不能为空"));
        }
        n
    } else {
        db::s(&existing, "name").unwrap_or_default()
    };
    if db::query_one(conn, "SELECT id FROM project_tag WHERE name = ? AND id <> ?", &[json!(name.clone()), json!(id.clone())])?.is_some() {
        return Err(ApiError::invalid("已有同名标签"));
    }
    let color = if p.get("color").is_some() {
        db::arg(db::s(p, "color"))
    } else {
        db::arg(db::s(&existing, "color"))
    };
    db::exec(conn, "UPDATE project_tag SET name = ?, color = ? WHERE id = ?", &[json!(name), color, json!(id.clone())])?;
    let row = db::query_one(conn, "SELECT * FROM project_tag WHERE id = ?", &[json!(id)])?
        .ok_or_else(|| ApiError::msg("标签更新后读不到"))?;
    Ok(json!(row))
}

fn remove_tag(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    db::exec(conn, "DELETE FROM project_tag WHERE id = ?", &[json!(id)])?;
    Ok(json!(true))
}

fn tasks_of(conn: &Connection, project_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = db::query(
        conn,
        "SELECT t.*, p.name AS project_name, p.color AS project_color \
         FROM project_task t JOIN project p ON p.id = t.project_id \
         WHERE t.project_id = ? ORDER BY t.sort ASC, t.created_at DESC",
        &[json!(project_id)],
    )?;
    let mut rows = rows;
    attach_tags(conn, &mut rows)?;
    mark_links(&mut rows);
    Ok(rows)
}

/// 详情/看板里的任务行要带上 hasTodo / hasSchedule，前端据此把「转为待办」换成「已转待办」。
/// 之前只有单条 task_row 计算这两个标记，列表接口没算，菜单永远显示可转，点了以为没成功。
fn mark_links(rows: &mut [Value]) {
    for r in rows.iter_mut() {
        let has_todo = r.get("todoId").map(|v| !v.is_null()).unwrap_or(false);
        let has_schedule = r.get("scheduleId").map(|v| !v.is_null()).unwrap_or(false);
        if let Some(obj) = r.as_object_mut() {
            obj.insert("hasTodo".into(), json!(has_todo));
            obj.insert("hasSchedule".into(), json!(has_schedule));
        }
    }
}

fn get_project(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let row = db::query_one(conn, "SELECT * FROM project WHERE id = ?", &[json!(id.clone())])?
        .ok_or_else(|| ApiError::not_found("项目"))?;
    let mut counts = counts_of(conn, Some(&id))?;
    let c = counts.remove(&id).unwrap_or_default();
    let mut out = with_counts(&row, &c);
    let tasks = tasks_of(conn, &id)?;
    // 近 7 天专注分钟：项目任务转成待办后，番茄钟按 todo.id 记账。
    let since = db::now_ms() - 7 * 86_400_000;
    let focus = db::scalar_i64(
        conn,
        "SELECT COALESCE(SUM(ps.actual_min), 0) FROM pomodoro_session ps \
         JOIN project_task pt ON pt.todo_id = ps.task_id \
         WHERE pt.project_id = ? AND ps.started_at >= ?",
        &[json!(id), json!(since)],
    )
    .unwrap_or(0);
    // 本周（周一起）与累计专注，单位分钟；数据同样来自经 todo 关联的番茄钟
    // 本周一 00:00（本地时区）换算成毫秒：SQLite 的 julianday 起点是 4713 BC，减 2440587.5 得 Unix 天
    let week_start = db::scalar_i64(
        conn,
        "SELECT CAST((julianday('now','localtime','start of day', \
            '-' || ((strftime('%w','now','localtime') + 6) % 7) || ' days') - 2440587.5) * 86400000 AS INTEGER)",
        &[],
    )
    .unwrap_or(0);
    let focus_week = db::scalar_i64(
        conn,
        "SELECT COALESCE(SUM(ps.actual_min), 0) FROM pomodoro_session ps \
         JOIN project_task pt ON pt.todo_id = ps.task_id \
         WHERE pt.project_id = ? AND ps.started_at >= ?",
        &[json!(id), json!(week_start)],
    )
    .unwrap_or(0);
    let focus_total = db::scalar_i64(
        conn,
        "SELECT COALESCE(SUM(ps.actual_min), 0) FROM pomodoro_session ps \
         JOIN project_task pt ON pt.todo_id = ps.task_id WHERE pt.project_id = ?",
        &[json!(id)],
    )
    .unwrap_or(0);
    // 近 7 天按任务分布，取前 3，给详情面板画「时间花在哪」
    let focus_by_task = db::query(
        conn,
        "SELECT pt.id AS task_id, pt.title AS title, SUM(ps.actual_min) AS minutes \
         FROM pomodoro_session ps JOIN project_task pt ON pt.todo_id = ps.task_id \
         WHERE pt.project_id = ? AND ps.started_at >= ? \
         GROUP BY pt.id ORDER BY minutes DESC LIMIT 3",
        &[json!(id), json!(since)],
    )
    .unwrap_or_default();
    if let Some(obj) = out.as_object_mut() {
        obj.insert("tasks".to_string(), json!(tasks));
        obj.insert("focusMinutes".to_string(), json!(focus));
        obj.insert("focusWeek".to_string(), json!(focus_week));
        obj.insert("focusTotal".to_string(), json!(focus_total));
        obj.insert("focusByTask".to_string(), json!(focus_by_task));
    }
    Ok(out)
}

fn create_project(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let name = s_of(p.get("name"));
    if name.is_empty() {
        return Err(ApiError::invalid("项目名不能为空"));
    }
    // 起止日期是项目排期的唯一依据：新建时必填，目标日期不得早于开始日期
    let start_date = s_of(p.get("startDate"));
    let due_date = s_of(p.get("dueDate"));
    if start_date.is_empty() || due_date.is_empty() {
        return Err(ApiError::invalid("项目必须有开始日期和目标日期"));
    }
    if due_date < start_date {
        return Err(ApiError::invalid("目标日期不能早于开始日期"));
    }
    let status = pick_one(p.get("status"), &PROJECT_STATUS, "规划中", "项目状态")?;
    let priority = pick_one(p.get("priority"), &PROJECT_PRIORITY, "中", "优先级")?;
    let mode = if s_of(p.get("progressMode")) == "manual" { "manual" } else { "auto" };
    let manual = db::i64v(p, "progressManual").unwrap_or(0).clamp(0, 100);
    let t = db::now_ms();
    let id = db::uid("proj");
    db::exec(
        conn,
        "INSERT INTO project (id,name,description,status,priority,color,progress_mode,progress_manual,\
         start_date,due_date,repo_path,sort,archived_at,created_at,updated_at) \
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,NULL,?,?)",
        &[
            json!(id.clone()),
            json!(name),
            json!(s_of(p.get("description"))),
            json!(status),
            json!(priority),
            db::arg(db::s(p, "color")),
            json!(mode),
            json!(manual),
            json!(start_date),
            json!(due_date),
            db::arg(db::s(p, "repoPath")),
            json!(db::i64v(p, "sort").unwrap_or(0)),
            json!(t),
            json!(t),
        ],
    )?;
    get_project(conn, &json!({ "id": id }))
}

const PROJECT_FIELDS: &[(&str, &str)] = &[
    ("name", "name"),
    ("description", "description"),
    ("status", "status"),
    ("priority", "priority"),
    ("color", "color"),
    ("progressMode", "progress_mode"),
    ("progressManual", "progress_manual"),
    ("startDate", "start_date"),
    ("dueDate", "due_date"),
    ("repoPath", "repo_path"),
    ("sort", "sort"),
];

fn update_project(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    if db::scalar_i64(conn, "SELECT COUNT(*) FROM project WHERE id = ?", &[json!(id.clone())])? == 0 {
        return Err(ApiError::not_found("项目"));
    }
    if has(p, "status") {
        pick_one(p.get("status"), &PROJECT_STATUS, "规划中", "项目状态")?;
    }
    if has(p, "priority") {
        pick_one(p.get("priority"), &PROJECT_PRIORITY, "中", "优先级")?;
    }
    if has(p, "progressMode") {
        let mode = s_of(p.get("progressMode"));
        if mode != "auto" && mode != "manual" {
            return Err(ApiError::invalid("进度模式只能是 auto 或 manual"));
        }
    }
    // 编辑时也不允许把起止日期清空或倒挂：先按「本次改动 + 现有值」合成最终日期再校验
    if has(p, "startDate") || has(p, "dueDate") {
        let cur = db::query_one(
            conn,
            "SELECT start_date, due_date FROM project WHERE id = ?",
            &[json!(id.clone())],
        )?
        .unwrap_or(Value::Null);
        let next_start = if has(p, "startDate") { s_of(p.get("startDate")) } else { s_of(cur.get("startDate")) };
        let next_due = if has(p, "dueDate") { s_of(p.get("dueDate")) } else { s_of(cur.get("dueDate")) };
        if next_start.is_empty() || next_due.is_empty() {
            return Err(ApiError::invalid("项目必须有开始日期和目标日期"));
        }
        if next_due < next_start {
            return Err(ApiError::invalid("目标日期不能早于开始日期"));
        }
    }
    let mut sets: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    for (key, col) in PROJECT_FIELDS.iter() {
        if !has(p, key) {
            continue;
        }
        let mut value = p.get(*key).cloned().unwrap_or(Value::Null);
        if *key == "progressManual" {
            value = json!(db::i64v(p, "progressManual").unwrap_or(0).clamp(0, 100));
        }
        if *key == "name" && s_of(Some(&value)).is_empty() {
            return Err(ApiError::invalid("项目名不能为空"));
        }
        sets.push(format!("{} = ?", col));
        args.push(value);
    }
    if sets.is_empty() {
        return get_project(conn, p);
    }
    sets.push("updated_at = ?".to_string());
    args.push(json!(db::now_ms()));
    args.push(json!(id));
    db::exec(conn, &format!("UPDATE project SET {} WHERE id = ?", sets.join(", ")), &args)?;
    get_project(conn, p)
}

fn set_archived(conn: &Connection, p: &Value, archived: bool) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let t = db::now_ms();
    let n = db::exec(
        conn,
        "UPDATE project SET archived_at = ?, updated_at = ? WHERE id = ?",
        &[if archived { json!(t) } else { Value::Null }, json!(t), json!(id.clone())],
    )?;
    if n == 0 {
        return Err(ApiError::not_found("项目"));
    }
    Ok(json!({ "id": id, "archived": archived }))
}

fn remove_project(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    // 项目任务随项目级联删除（FK ON DELETE CASCADE）；已经转成待办的待办保留，只解绑。
    let n = db::exec(conn, "DELETE FROM project WHERE id = ?", &[json!(id.clone())])?;
    if n == 0 {
        return Err(ApiError::not_found("项目"));
    }
    db::exec(conn, "UPDATE project_plan SET project_id = NULL WHERE project_id = ?", &[json!(id.clone())])?;
    Ok(json!({ "id": id }))
}

// --------------------------- 项目任务 ---------------------------

const TASK_FIELDS: &[(&str, &str)] = &[
    ("title", "title"),
    ("notes", "notes"),
    ("status", "status"),
    ("priority", "priority"),
    ("dueAt", "due_at"),
    ("remindBefore", "remind_before"),
    ("estimateMin", "estimate_min"),
    ("spentMin", "spent_min"),
    ("blockedReason", "blocked_reason"),
    ("sort", "sort"),
];

fn task_row(conn: &Connection, id: &str) -> Result<Value, ApiError> {
    let mut row = db::query_one(
        conn,
        "SELECT t.*, p.name AS project_name, p.color AS project_color \
         FROM project_task t JOIN project p ON p.id = t.project_id WHERE t.id = ?",
        &[json!(id)],
    )?
    .ok_or_else(|| ApiError::not_found("项目任务"))?;
    let has_todo = row.get("todoId").map(|v| !v.is_null()).unwrap_or(false);
    let has_schedule = row.get("scheduleId").map(|v| !v.is_null()).unwrap_or(false);
    if let Some(obj) = row.as_object_mut() {
        obj.insert("hasTodo".to_string(), json!(has_todo));
        obj.insert("hasSchedule".to_string(), json!(has_schedule));
    }
    let mut rows = vec![row];
    attach_tags(conn, &mut rows)?;
    Ok(rows.remove(0))
}

fn create_task(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let project_id = s_of(p.get("projectId"));
    if db::scalar_i64(conn, "SELECT COUNT(*) FROM project WHERE id = ?", &[json!(project_id.clone())])? == 0 {
        return Err(ApiError::not_found("项目"));
    }
    let title = s_of(p.get("title"));
    if title.is_empty() {
        return Err(ApiError::invalid("任务标题不能为空"));
    }
    let status = pick_one(p.get("status"), &TASK_STATUS, "待办", "任务状态")?;
    let priority = pick_quadrant(p.get("priority"), "优先级")?;
    let t = db::now_ms();
    let id = db::uid("pt");
    let sort = db::scalar_i64(
        conn,
        "SELECT COALESCE(MAX(sort), 0) + 1 FROM project_task WHERE project_id = ?",
        &[json!(project_id.clone())],
    )?;
    let started = if status == "进行中" || status == "已阻塞" { json!(t) } else { Value::Null };
    let completed = if status == "已完成" { json!(t) } else { Value::Null };
    db::exec(
        conn,
        "INSERT INTO project_task (id,project_id,title,notes,status,priority,due_at,remind_before,\
         estimate_min,spent_min,blocked_reason,todo_id,schedule_id,sort,started_at,completed_at,created_at,updated_at) \
         VALUES (?,?,?,?,?,?,?,?,?,?,?,NULL,NULL,?,?,?,?,?)",
        &[
            json!(id.clone()),
            json!(project_id),
            json!(title),
            json!(s_of(p.get("notes"))),
            json!(status),
            json!(priority),
            db::argi(db::i64v(p, "dueAt")),
            json!(db::i64v(p, "remindBefore").unwrap_or(0)),
            db::argi(db::i64v(p, "estimateMin")),
            json!(db::i64v(p, "spentMin").unwrap_or(0)),
            db::arg(db::s(p, "blockedReason")),
            json!(sort),
            started,
            completed,
            json!(t),
            json!(t),
        ],
    )?;
    if let Some(tag_ids) = task_tag_ids(p, "tagIds") {
        set_task_tags(conn, &id, &tag_ids)?;
    }
    task_row(conn, &id)
}

fn update_task(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let current = task_row(conn, &id)?;
    if has(p, "status") {
        pick_one(p.get("status"), &TASK_STATUS, "待办", "任务状态")?;
    }
    if has(p, "priority") {
        pick_quadrant(p.get("priority"), "优先级")?;
    }
    let next_status = s_of(p.get("status"));
    let mut sets: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    // 编辑时允许换项目：先确认目标项目存在，再把 project_id 一起更新
    if has(p, "projectId") {
        let pid = s_of(p.get("projectId"));
        let old = s_of(current.get("projectId"));
        if !pid.is_empty() && pid != old {
            let exists = db::scalar_i64(conn, "SELECT COUNT(*) FROM project WHERE id = ?", &[json!(pid)])?;
            if exists == 0 {
                return Err(ApiError::not_found("项目"));
            }
            sets.push("project_id = ?".to_string());
            args.push(json!(pid));
        }
    }
    for (key, col) in TASK_FIELDS.iter() {
        if !has(p, key) {
            continue;
        }
        let value = match *key {
            "title" => {
                let v = s_of(p.get("title"));
                if v.is_empty() {
                    return Err(ApiError::invalid("任务标题不能为空"));
                }
                json!(v)
            }
            "dueAt" => db::argi(db::i64v(p, "dueAt")),
            "priority" => json!(pick_quadrant(p.get("priority"), "优先级")?),
            "estimateMin" => db::argi(db::i64v(p, "estimateMin")),
            "remindBefore" | "spentMin" | "sort" => json!(db::i64v(p, key).unwrap_or(0)),
            _ => p.get(*key).cloned().unwrap_or(Value::Null),
        };
        sets.push(format!("{} = ?", col));
        args.push(value);
    }
    if !next_status.is_empty() {
        let t = db::now_ms();
        if next_status == "已完成" {
            sets.push("completed_at = ?".to_string());
            args.push(json!(t));
        } else {
            sets.push("completed_at = NULL".to_string());
        }
        if next_status == "进行中" || next_status == "已阻塞" {
            let was = current.get("startedAt").map(|v| v.is_null()).unwrap_or(true);
            if was {
                sets.push("started_at = ?".to_string());
                args.push(json!(t));
            }
        }
    }
    // 只改标签时 sets 为空也要落库，所以先处理标签再判断
    if has(p, "tagIds") {
        if let Some(tag_ids) = task_tag_ids(p, "tagIds") {
            set_task_tags(conn, &id, &tag_ids)?;
        }
    }
    if sets.is_empty() {
        return Ok(task_row(conn, &id)?);
    }
    sets.push("updated_at = ?".to_string());
    args.push(json!(db::now_ms()));
    args.push(json!(id.clone()));
    db::exec(conn, &format!("UPDATE project_task SET {} WHERE id = ?", sets.join(", ")), &args)?;
    sync_from_task(conn, &id)?;
    task_row(conn, &id)
}

fn move_task(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let status = pick_one(p.get("status"), &TASK_STATUS, "待办", "任务状态")?;
    update_task(conn, &json!({ "id": id, "status": status }))
}

/// 删除任务：连带删掉由它转换出的待办与日程（前端确认框已明确提示会一起删除），
/// 否则待办/日程会变成无主数据留在清单与日历里。
fn remove_task(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let row = db::query_one(
        conn,
        "SELECT todo_id, schedule_id FROM project_task WHERE id = ?",
        &[json!(id.clone())],
    )?
    .ok_or_else(|| ApiError::not_found("项目任务"))?;
    let text = |v: Option<&Value>| v.and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    let todo_id = text(row.get("todoId"));
    let mut schedule_id = text(row.get("scheduleId"));
    if schedule_id.is_none() {
        if let Some(tid) = &todo_id {
            let trow = db::query_one(conn, "SELECT schedule_id FROM todo WHERE id = ?", &[json!(tid)])?;
            schedule_id = trow.and_then(|r| text(r.get("scheduleId")));
        }
    }
    if let Some(sid) = &schedule_id {
        // 先解绑所有引用，再删日程本身；todo 也会随任务一起删，这里解绑只是保持中间状态一致。
        unlink_schedule(conn, sid)?;
        db::exec(conn, "DELETE FROM schedule WHERE id = ?", &[json!(sid)])?;
    }
    if let Some(tid) = &todo_id {
        db::exec(conn, "DELETE FROM todo WHERE id = ?", &[json!(tid)])?;
    }
    let n = db::exec(conn, "DELETE FROM project_task WHERE id = ?", &[json!(id.clone())])?;
    if n == 0 {
        return Err(ApiError::not_found("项目任务"));
    }
    Ok(json!({
        "id": id,
        "deletedTodo": todo_id.is_some(),
        "deletedSchedule": schedule_id.is_some(),
    }))
}

fn board(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let project_id = db::s(p, "projectId").filter(|v| !v.is_empty());
    let all_done = db::boolv(p, "allDone").unwrap_or(false);
    let only_overdue = db::boolv(p, "onlyOverdue").unwrap_or(false);
    let tag_id = db::s(p, "tagId").filter(|v| !v.is_empty());
    let now = db::now_ms();
    let projects = list_projects(conn, false)?;
    let since = db::now_ms() - 7 * 86_400_000;
    let mut columns: Vec<Value> = Vec::new();
    // 看板固定四列；「已取消」不单独立列（它只参与统计），仍可在项目详情里看到
    for status in TASK_STATUS.iter().filter(|s| **s != "已取消") {
        let mut sql = String::from(
            "SELECT t.*, p.name AS project_name, p.color AS project_color \
             FROM project_task t JOIN project p ON p.id = t.project_id \
             WHERE p.archived_at IS NULL AND t.status = ?",
        );
        let mut params: Vec<Value> = vec![json!(status)];
        if let Some(pid) = &project_id {
            sql.push_str(" AND t.project_id = ?");
            params.push(json!(pid));
        }
        if *status == "已完成" && !all_done {
            sql.push_str(" AND COALESCE(t.completed_at, t.updated_at) >= ?");
            params.push(json!(since));
        }
        if only_overdue {
            // 逾期 = 有截止时间、已过期、且没做完
            sql.push_str(" AND t.due_at IS NOT NULL AND t.due_at < ? AND t.status NOT IN ('已完成','已取消')");
            params.push(json!(now));
        }
        if let Some(tid) = &tag_id {
            sql.push_str(" AND EXISTS (SELECT 1 FROM project_task_tag l WHERE l.task_id = t.id AND l.tag_id = ?)");
            params.push(json!(tid));
        }
        sql.push_str(" ORDER BY t.sort ASC, t.due_at IS NULL, t.due_at ASC, t.created_at DESC");
        let mut rows = db::query(conn, &sql, &params)?;
        attach_tags(conn, &mut rows)?;
        mark_links(&mut rows);
        columns.push(json!({ "status": status, "tasks": rows }));
    }
    Ok(json!({
        "columns": columns,
        "projects": projects.get("items").cloned().unwrap_or(json!([])),
    }))
}

// --------------------------- 转待办 / 转日程 / 解绑 ---------------------------


/// 转出的待办/日程归到「同名项目」的清单/日历：没有就顺手建一个，
/// 这样待办页按清单、日程页按日历一分组就能看到某个项目的全部任务。
fn project_group(conn: &Connection, task: &Value) -> Option<(String, String)> {
    let pid = s_of(task.get("projectId"));
    if pid.is_empty() {
        return None;
    }
    db::query_one(conn, "SELECT name, color FROM project WHERE id = ?", &[json!(pid)])
        .ok()
        .flatten()
        .and_then(|p| {
            let name = s_of(p.get("name"));
            if name.is_empty() {
                None
            } else {
                Some((name, s_of(p.get("color"))))
            }
        })
}

fn named_list(conn: &Connection, name: &str) -> Result<String, ApiError> {
    if let Some(row) = db::query_one(
        conn,
        "SELECT id FROM todo_list WHERE name = ? AND deleted_at IS NULL ORDER BY sort ASC LIMIT 1",
        &[json!(name)],
    )? {
        return Ok(s_of(row.get("id")));
    }
    let id = db::uid("list");
    let sort = db::scalar_i64(conn, "SELECT COALESCE(MAX(sort), 0) + 1 FROM todo_list", &[])?;
    db::exec(
        conn,
        "INSERT INTO todo_list (id, name, sort) VALUES (?, ?, ?)",
        &[json!(id.clone()), json!(name), json!(sort)],
    )?;
    Ok(id)
}

fn named_calendar(conn: &Connection, name: &str, color: &str) -> Result<String, ApiError> {
    if let Some(row) = db::query_one(
        conn,
        "SELECT id FROM schedule_calendar WHERE name = ? ORDER BY sort ASC LIMIT 1",
        &[json!(name)],
    )? {
        return Ok(s_of(row.get("id")));
    }
    let id = db::uid("cal");
    let sort = db::scalar_i64(conn, "SELECT COALESCE(MAX(sort), 0) + 1 FROM schedule_calendar", &[])?;
    let color = if color.is_empty() { "#0f766e" } else { color };
    db::exec(
        conn,
        "INSERT INTO schedule_calendar (id, name, color, visible, sort) VALUES (?, ?, ?, 1, ?)",
        &[json!(id.clone()), json!(name), json!(color), json!(sort)],
    )?;
    Ok(id)
}

fn convert_to_todo(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let task = task_row(conn, &id)?;
    if let Some(existing) = task.get("todoId").and_then(|v| v.as_str()) {
        // 关联的待办被删掉后 todo_id 会被置空；但历史脏数据可能还挂着一个不存在的 id，
        // 这时要重新建待办，而不是直接把陈旧 id 返回给前端。
        let alive = db::scalar_i64(conn, "SELECT COUNT(*) FROM todo WHERE id = ?", &[json!(existing)])?;
        if alive > 0 {
            return Ok(json!({ "todoId": existing, "task": task }));
        }
        db::exec(
            conn,
            "UPDATE project_task SET todo_id = NULL WHERE id = ?",
            &[json!(id.clone())],
        )?;
    }
    let status = match s_of(task.get("status")).as_str() {
        "已完成" => "已完成",
        "进行中" | "已阻塞" => "进行中",
        _ => "未开始",
    };
    // 清单用项目名：转了以后在待办页按清单分组即可看出属于哪个项目
    let group = project_group(conn, &task);
    let list_id = match &group {
        Some((name, _)) => Some(named_list(conn, name)?),
        None => None,
    };
    let mut patch = json!({
        "title": task.get("title").cloned().unwrap_or(Value::Null),
        "note": task.get("notes").cloned().unwrap_or(Value::Null),
        "priority": task.get("priority").cloned().unwrap_or(Value::Null),
        "dueAt": task.get("dueAt").cloned().unwrap_or(Value::Null),
        "status": status,
        "sourceType": "project_task",
        "sourceRef": id.clone(),
    });
    if let Some(list_id) = list_id {
        patch["listId"] = json!(list_id);
    }
    let todo_row = todo::create_raw(conn, &patch)?;
    let todo_id = todo_row.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if todo_id.is_empty() {
        return Err(ApiError::msg("转待办失败：没有拿到待办 id"));
    }
    let t = db::now_ms();
    db::exec(
        conn,
        "UPDATE project_task SET todo_id = ?, updated_at = ? WHERE id = ?",
        &[json!(todo_id.clone()), json!(t), json!(id.clone())],
    )?;
    Ok(json!({ "todoId": todo_id, "todo": todo_row, "task": task_row(conn, &id)? }))
}

fn convert_to_schedule(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let mut task = task_row(conn, &id)?;
    let mut todo_id = task.get("todoId").and_then(|v| v.as_str()).map(|v| v.to_string());
    if todo_id.is_none() {
        let converted = convert_to_todo(conn, &json!({ "id": id.clone() }))?;
        todo_id = converted.get("todoId").and_then(|v| v.as_str()).map(|v| v.to_string());
        task = task_row(conn, &id)?;
    }
    if let Some(existing) = task.get("scheduleId").and_then(|v| v.as_str()) {
        return Ok(json!({ "scheduleId": existing, "todoId": todo_id, "task": task }));
    }
    let now = db::now_ms();
    let start = db::i64v(&task, "dueAt").filter(|v| *v > 0).unwrap_or(now + 3_600_000);
    let end = start + 3_600_000;
    // 日程分类同样用项目名（没有同名日历时自动建一个，颜色沿用项目色）
    let mut payload = json!({
        "title": task.get("title").cloned().unwrap_or(Value::Null),
        "startAt": start,
        "endAt": end,
        "note": task.get("notes").cloned().unwrap_or(Value::Null),
        "remindMin": db::i64v(&task, "remindBefore").unwrap_or(10),
    });
    if let Some((name, color)) = project_group(conn, &task) {
        payload["calendarId"] = json!(named_calendar(conn, &name, &color)?);
    }
    let sch = schedule::create_raw(conn, &payload)?;
    let sch_id = sch.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if sch_id.is_empty() {
        return Err(ApiError::msg("转日程失败：没有拿到日程 id"));
    }
    let t = db::now_ms();
    db::exec(
        conn,
        "UPDATE project_task SET schedule_id = ?, due_at = ?, updated_at = ? WHERE id = ?",
        &[json!(sch_id.clone()), json!(start), json!(t), json!(id.clone())],
    )?;
    if let Some(tid) = &todo_id {
        db::exec(
            conn,
            "UPDATE todo SET schedule_id = ?, due_at = ?, updated_at = ? WHERE id = ?",
            &[json!(sch_id.clone()), json!(start), json!(t), json!(tid)],
        )?;
    }
    Ok(json!({
        "scheduleId": sch_id,
        "todoId": todo_id,
        "schedule": sch,
        "task": task_row(conn, &id)?,
    }))
}

fn unlink(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let what = s_of(p.get("what"));
    let task = task_row(conn, &id)?;
    let t = db::now_ms();
    match what.as_str() {
        "schedule" => {
            db::exec(
                conn,
                "UPDATE project_task SET schedule_id = NULL, updated_at = ? WHERE id = ?",
                &[json!(t), json!(id.clone())],
            )?;
        }
        "todo" => {
            let tid = task.get("todoId").and_then(|v| v.as_str()).map(|v| v.to_string());
            db::exec(
                conn,
                "UPDATE project_task SET todo_id = NULL, updated_at = ? WHERE id = ?",
                &[json!(t), json!(id.clone())],
            )?;
            // 待办本身保留，只把「来自项目任务」的出处标记去掉，避免它继续被当成联动项。
            if let Some(tid) = tid {
                db::exec(
                    conn,
                    "UPDATE todo SET source_type = NULL, source_ref = NULL, updated_at = ? WHERE id = ?",
                    &[json!(t), json!(tid)],
                )?;
            }
        }
        other => {
            return Err(ApiError::invalid(format!("unlink 目标只能是 todo 或 schedule，收到「{}」", other)));
        }
    }
    task_row(conn, &id)
}

// --------------------------- 同步（待办 / 日程） ---------------------------

/// 待办改了：把状态与文本镜像到关联的项目任务。
/// 「已阻塞」「已取消」是项目侧独有的状态，待办侧没有对应值，改动待办时保持它们不动，
/// 避免用户刚标完「已阻塞」又被待办的一侧覆盖回去。
pub(crate) fn sync_from_todo(conn: &Connection, todo_id: &str) -> Result<(), ApiError> {
    let Some(todo_row) = db::query_one(
        conn,
        "SELECT id,title,note,priority,due_at,status,done_at FROM todo WHERE id = ?",
        &[json!(todo_id)],
    )?
    else {
        return Ok(());
    };
    let Some(task) = db::query_one(conn, "SELECT id,status,started_at FROM project_task WHERE todo_id = ?", &[json!(todo_id)])?
    else {
        return Ok(());
    };
    let todo_status = s_of(todo_row.get("status"));
    let cur = s_of(task.get("status"));
    let next = if todo_status == "已完成" {
        "已完成"
    } else if cur == "已阻塞" || cur == "已取消" {
        cur.as_str()
    } else if todo_status == "进行中" {
        "进行中"
    } else {
        "待办"
    };
    let t = db::now_ms();
    let completed_at = if next == "已完成" {
        todo_row.get("doneAt").cloned().unwrap_or(json!(t))
    } else {
        Value::Null
    };
    let started_null = task.get("startedAt").map(|v| v.is_null()).unwrap_or(true);
    let started_at = if next == "进行中" && started_null { json!(t) } else { task.get("startedAt").cloned().unwrap_or(Value::Null) };
    db::exec(
        conn,
        "UPDATE project_task SET title = ?, notes = ?, priority = ?, due_at = ?, status = ?, \
         completed_at = ?, started_at = ?, updated_at = ? WHERE id = ?",
        &[
            todo_row.get("title").cloned().unwrap_or(Value::Null),
            todo_row.get("note").cloned().unwrap_or(Value::Null),
            todo_row.get("priority").cloned().unwrap_or(Value::Null),
            todo_row.get("dueAt").cloned().unwrap_or(Value::Null),
            json!(next),
            completed_at,
            started_at,
            json!(t),
            task.get("id").cloned().unwrap_or(Value::Null),
        ],
    )?;
    Ok(())
}

/// 项目任务改了：镜像回关联的待办（没有关联就什么都不做）。
/// 直接写 SQL 而不是走 `todo::update_raw`，否则会再触发一次 sync_from_todo 形成回声。
fn sync_from_task(conn: &Connection, task_id: &str) -> Result<(), ApiError> {
    let Some(task) = db::query_one(conn, "SELECT * FROM project_task WHERE id = ?", &[json!(task_id)])? else {
        return Ok(());
    };
    let Some(todo_id) = task.get("todoId").and_then(|v| v.as_str()).map(|v| v.to_string()) else {
        return Ok(());
    };
    let next = match s_of(task.get("status")).as_str() {
        "已完成" => "已完成",
        "进行中" | "已阻塞" => "进行中",
        _ => "未开始",
    };
    let t = db::now_ms();
    let done_at = if next == "已完成" {
        task.get("completedAt").cloned().unwrap_or(json!(t))
    } else {
        Value::Null
    };
    db::exec(
        conn,
        "UPDATE todo SET title = ?, note = ?, priority = ?, due_at = ?, status = ?, done_at = ?, updated_at = ? WHERE id = ?",
        &[
            task.get("title").cloned().unwrap_or(Value::Null),
            task.get("notes").cloned().unwrap_or(Value::Null),
            task.get("priority").cloned().unwrap_or(Value::Null),
            task.get("dueAt").cloned().unwrap_or(Value::Null),
            json!(next),
            done_at,
            json!(t),
            json!(todo_id),
        ],
    )?;
    Ok(())
}

/// 日程的 start_at 是唯一时间源：改完写回待办与项目任务的截止时间。
pub(crate) fn sync_schedule_time(conn: &Connection, schedule_id: &str) -> Result<(), ApiError> {
    let Some(sch) = db::query_one(conn, "SELECT id,start_at FROM schedule WHERE id = ?", &[json!(schedule_id)])? else {
        return Ok(());
    };
    let start = sch.get("startAt").cloned().unwrap_or(Value::Null);
    let t = db::now_ms();
    db::exec(
        conn,
        "UPDATE project_task SET due_at = ?, updated_at = ? WHERE schedule_id = ?",
        &[start.clone(), json!(t), json!(schedule_id)],
    )?;
    db::exec(
        conn,
        "UPDATE todo SET due_at = ?, updated_at = ? WHERE schedule_id = ?",
        &[start, json!(t), json!(schedule_id)],
    )?;
    Ok(())
}

/// 日程被删除：只清两侧的 schedule_id，不动时间与状态。
pub(crate) fn unlink_schedule(conn: &Connection, schedule_id: &str) -> Result<(), ApiError> {
    let t = db::now_ms();
    db::exec(
        conn,
        "UPDATE project_task SET schedule_id = NULL, updated_at = ? WHERE schedule_id = ?",
        &[json!(t), json!(schedule_id)],
    )?;
    db::exec(
        conn,
        "UPDATE todo SET schedule_id = NULL, updated_at = ? WHERE schedule_id = ?",
        &[json!(t), json!(schedule_id)],
    )?;
    Ok(())
}

#[cfg(test)]
mod project_tests {
    use super::*;

    fn temp_db() -> (std::path::PathBuf, Connection) {
        // 沙箱里 %TEMP%（AppData）不可写，测试目录放到项目 target 下，随构建产物一起被忽略。
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("tk-project-{}", db::uid("t")));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let (conn, _applied) = db::open(&dir.join("toolkit.db")).expect("开临时库");
        (dir, conn)
    }

    #[test]
    fn progress_auto_and_manual() {
        assert_eq!(progress_of(4, 2, 0, "auto", None), 50);
        assert_eq!(progress_of(4, 3, 1, "auto", None), 100, "已取消的不进分母");
        assert_eq!(progress_of(0, 0, 0, "auto", None), 0);
        assert_eq!(progress_of(2, 2, 2, "auto", None), 0, "分母为 0 时按 0 处理");
        assert_eq!(progress_of(9, 0, 0, "manual", Some(37)), 37);
        assert_eq!(progress_of(9, 0, 0, "manual", Some(180)), 100, "manual 要夹在 0-100");
    }

    #[test]
    fn convert_to_todo_then_todo_status_syncs_back() {
        let (dir, conn) = temp_db();
        let proj = handle(&conn, "create", &json!({ "name": "移植测试项目", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).expect("建项目");
        let pid = proj.get("id").and_then(|v| v.as_str()).unwrap().to_string();

        let task = handle(&conn, "createTask", &json!({ "projectId": pid, "title": "写方案" })).expect("建任务");
        let tid = task.get("id").and_then(|v| v.as_str()).unwrap().to_string();

        let conv = handle(&conn, "convertToTodo", &json!({ "id": tid })).expect("转待办");
        let todo_id = conv.get("todoId").and_then(|v| v.as_str()).unwrap().to_string();
        assert!(!todo_id.is_empty(), "转待办要拿到 todo id");
        // 待办清单用项目名
        let list_name = db::query_one(
            &conn,
            "SELECT l.name AS name FROM todo t JOIN todo_list l ON l.id = t.list_id WHERE t.id = ?",
            &[json!(todo_id.clone())],
        )
        .unwrap()
        .and_then(|r| r.get("name").and_then(|v| v.as_str()).map(|v| v.to_string()))
        .unwrap_or_default();
        assert_eq!(list_name, "移植测试项目", "转出的待办应落进同名清单");

        // 待办完成 → 项目任务也完成
        todo::handle(&conn, "update", &json!({ "id": todo_id, "status": "已完成" })).expect("完成待办");
        let board = handle(&conn, "board", &json!({})).expect("看板");
        let done = board
            .get("columns")
            .and_then(|v| v.as_array())
            .and_then(|cols| cols.iter().find(|c| c.get("status").and_then(|s| s.as_str()) == Some("已完成")))
            .and_then(|c| c.get("tasks"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        assert!(done.iter().any(|t| t.get("id").and_then(|v| v.as_str()) == Some(tid.as_str())), "完成待办后项目任务应进已完成列");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn convert_to_schedule_writes_time_back() {
        let (dir, conn) = temp_db();
        let proj = handle(&conn, "create", &json!({ "name": "日程联动", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).expect("建项目");
        let pid = proj.get("id").and_then(|v| v.as_str()).unwrap().to_string();
        let task = handle(&conn, "createTask", &json!({ "projectId": pid, "title": "开会" })).expect("建任务");
        let tid = task.get("id").and_then(|v| v.as_str()).unwrap().to_string();

        let conv = handle(&conn, "convertToSchedule", &json!({ "id": tid })).expect("转日程");
        let sch_id = conv.get("scheduleId").and_then(|v| v.as_str()).unwrap().to_string();
        assert!(!sch_id.is_empty(), "转日程要拿到 schedule id");
        let cal_name = db::query_one(
            &conn,
            "SELECT c.name AS name FROM schedule s JOIN schedule_calendar c ON c.id = s.calendar_id WHERE s.id = ?",
            &[json!(sch_id.clone())],
        )
        .unwrap()
        .and_then(|r| r.get("name").and_then(|v| v.as_str()).map(|v| v.to_string()))
        .unwrap_or_default();
        assert_eq!(cal_name, "日程联动", "转出的日程应落进同名日历");

        let start = 1_800_000_000_000i64;
        schedule::handle(&conn, "update", &json!({ "id": sch_id, "startAt": start, "endAt": start + 600_000 }))
            .expect("改日程时间");

        let detail = handle(&conn, "get", &json!({ "id": pid })).expect("项目详情");
        let row = detail
            .get("tasks")
            .and_then(|v| v.as_array())
            .and_then(|rows| rows.iter().find(|r| r.get("id").and_then(|v| v.as_str()) == Some(tid.as_str())))
            .cloned()
            .expect("详情里应含该任务");
        assert_eq!(row.get("dueAt").and_then(|v| v.as_i64()), Some(start), "日程时间要写回任务截止");

        // 删日程：只解绑，不删任务
        schedule::handle(&conn, "remove", &json!({ "id": sch_id })).expect("删日程");
        let after = task_row(&conn, &tid).expect("删日程后任务仍在");
        assert!(after.get("scheduleId").map(|v| v.is_null()).unwrap_or(true), "删日程后只解绑");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_task_cascades_into_linked_todo_and_schedule() {
        let (dir, conn) = temp_db();
        let pid = s_of(handle(&conn, "create", &json!({ "name": "级联删除", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).unwrap().get("id"));
        let task = create_task(&conn, &json!({ "projectId": pid.clone(), "title": "整条链路" })).unwrap();
        let tid = s_of(task.get("id"));
        let conv = convert_to_schedule(&conn, &json!({ "id": tid.clone() })).unwrap();
        let todo_id = s_of(conv.get("todoId"));
        let sch_id = s_of(conv.get("scheduleId"));
        assert!(!todo_id.is_empty() && !sch_id.is_empty(), "转日程会同时生成待办");

        let res = remove_task(&conn, &json!({ "id": tid.clone() })).unwrap();
        assert_eq!(res.get("deletedTodo").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(res.get("deletedSchedule").and_then(|v| v.as_bool()), Some(true));
        let count = |sql: &str, id: &str| db::scalar_i64(&conn, sql, &[json!(id)]).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM project_task WHERE id = ?", &tid), 0);
        assert_eq!(count("SELECT COUNT(*) FROM todo WHERE id = ?", &todo_id), 0, "关联待办要一起删");
        assert_eq!(count("SELECT COUNT(*) FROM schedule WHERE id = ?", &sch_id), 0, "关联日程要一起删");
        // 同名清单/日历是转换时建的容器，不属于这条任务，保留
        assert_eq!(count("SELECT COUNT(*) FROM todo_list WHERE name = ?", "级联删除"), 1);

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tags_attach_and_board_filters() {
        let (dir, conn) = temp_db();
        let proj = s_of(handle(&conn, "create", &json!({ "name": "标签测试项目", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).unwrap().get("id"));
        let tag = create_tag(&conn, &json!({ "name": "紧急", "color": "#dc2626" })).unwrap();
        let tag_id = s_of(tag.get("tag").and_then(|t| t.get("id")));
        let task = create_task(
            &conn,
            &json!({ "projectId": proj, "title": "带标签的任务", "tagIds": [tag_id.clone()] }),
        )
        .unwrap();
        assert_eq!(task.get("tags").and_then(|v| v.as_array()).map(|a| a.len()), Some(1));

        // 只看逾期：新建一个已过期的任务后才应出现在结果里
        let past = db::now_ms() - 3_600_000;
        create_task(&conn, &json!({ "projectId": proj, "title": "逾期任务", "dueAt": past })).unwrap();
        let all = board(&conn, &json!({})).unwrap();
        let overdue = board(&conn, &json!({ "onlyOverdue": true })).unwrap();
        let count = |b: &Value| {
            b.get("columns").and_then(|c| c.as_array()).map(|cols| {
                cols.iter()
                    .flat_map(|c| c.get("tasks").and_then(|t| t.as_array()).cloned().unwrap_or_default())
                    .count()
            }).unwrap_or(0)
        };
        assert_eq!(count(&all), 2);
        assert_eq!(count(&overdue), 1);

        // 按标签筛选只留挂了标签的那条
        let by_tag = board(&conn, &json!({ "tagId": tag_id })).unwrap();
        assert_eq!(count(&by_tag), 1);

        // 项目统计里能看到逾期数
        let listv = list_projects(&conn, false).unwrap();
        let item = &listv["items"][0];
        assert_eq!(item.get("overdueCount").and_then(|v| v.as_i64()), Some(1));

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 项目详情的专注统计：只统计挂在该项目任务上的番茄钟（经 todo_id 关联）
    #[test]
    fn focus_stats_count_linked_sessions() {
        let (dir, conn) = temp_db();
        let proj = s_of(handle(&conn, "create", &json!({ "name": "专注测试", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).unwrap().get("id"));
        let task = handle(&conn, "createTask", &json!({ "projectId": proj, "title": "写代码" })).unwrap();
        let task_id = s_of(task.get("id"));
        let todo_id = s_of(handle(&conn, "convertToTodo", &json!({ "id": task_id })).unwrap().get("todoId"));
        let now = db::now_ms();
        for i in 0..3 {
            db::exec(
                &conn,
                "INSERT INTO pomodoro_session (id, task_type, task_id, tag, planned_min, actual_min, started_at, ended_at, status) \
                 VALUES (?, 'todo', ?, NULL, 25, 20, ?, ?, '已完成')",
                &[json!(format!("pomo_t{}", i)), json!(todo_id), json!(now - i * 86_400_000), json!(now - i * 86_400_000 + 1_200_000)],
            )
            .unwrap();
        }
        let detail = handle(&conn, "get", &json!({ "id": proj })).unwrap();
        assert_eq!(detail.get("focusTotal").and_then(|v| v.as_i64()), Some(60), "累计专注分钟");
        assert_eq!(detail.get("focusMinutes").and_then(|v| v.as_i64()), Some(60), "近 7 天专注分钟");
        let by_task = detail.get("focusByTask").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        assert_eq!(by_task.len(), 1);
        assert_eq!(by_task[0].get("minutes").and_then(|v| v.as_i64()), Some(60));
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_filters_out_of_list() {
        let (dir, conn) = temp_db();
        let proj = handle(&conn, "create", &json!({ "name": "归档测试", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).expect("建项目");
        let pid = proj.get("id").and_then(|v| v.as_str()).unwrap().to_string();
        handle(&conn, "archive", &json!({ "id": pid })).expect("归档");

        let list = handle(&conn, "list", &json!({})).expect("列表");
        let items = list.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        assert!(items.is_empty(), "归档项目默认不出现在列表里");

        let all = handle(&conn, "list", &json!({ "includeArchived": true })).expect("含归档");
        let all_items = all.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        assert_eq!(all_items.len(), 1, "includeArchived 要含归档项目");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_project_keeps_converted_todo() {
        let (dir, conn) = temp_db();
        let proj = handle(&conn, "create", &json!({ "name": "删除测试", "startDate": "2026-01-01", "dueDate": "2026-12-31" })).expect("建项目");
        let pid = proj.get("id").and_then(|v| v.as_str()).unwrap().to_string();
        let task = handle(&conn, "createTask", &json!({ "projectId": pid, "title": "留下我" })).expect("建任务");
        let tid = task.get("id").and_then(|v| v.as_str()).unwrap().to_string();
        let conv = handle(&conn, "convertToTodo", &json!({ "id": tid })).expect("转待办");
        let todo_id = conv.get("todoId").and_then(|v| v.as_str()).unwrap().to_string();

        handle(&conn, "remove", &json!({ "id": pid })).expect("删项目");
        let kept = db::scalar_i64(&conn, "SELECT COUNT(*) FROM todo WHERE id = ?", &[json!(todo_id)]).unwrap();
        assert_eq!(kept, 1, "已转成待办的不随项目删除");
        let tasks = db::scalar_i64(&conn, "SELECT COUNT(*) FROM project_task WHERE project_id = ?", &[json!(pid)]).unwrap();
        assert_eq!(tasks, 0, "项目任务应随项目级联删除");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_backfills_plan_projects() {
        let (dir, conn) = temp_db();
        // 迁移 017 的存量回填：project_plan → project
        let existing = db::scalar_i64(&conn, "SELECT COUNT(*) FROM project_plan", &[]).unwrap();
        let projects = db::scalar_i64(&conn, "SELECT COUNT(*) FROM project", &[]).unwrap();
        assert_eq!(projects, existing, "每条 project_plan 都应有一个对应项目");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn handle(conn: &Connection, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        // 项目计划：Agent 提交计划 |> 清单 + 待办 + 子任务（原样保留）
        "writePlan" => write_plan(conn, p),
        "readPlan" => read_plan(conn, p),
        "updatePlanItem" => update_plan_item(conn, p),
        "planMeta" => plan_meta(conn, p),
        "listPlans" => list_plans(conn),
        // 项目与项目任务
        "list" => list_projects(conn, db::boolv(p, "includeArchived").unwrap_or(false)),
        "get" => get_project(conn, p),
        "create" => db::with_tx(conn, |tx| create_project(tx, p)),
        "update" => db::with_tx(conn, |tx| update_project(tx, p)),
        "archive" => db::with_tx(conn, |tx| set_archived(tx, p, true)),
        "unarchive" => db::with_tx(conn, |tx| set_archived(tx, p, false)),
        "remove" => db::with_tx(conn, |tx| remove_project(tx, p)),
        "board" => board(conn, p),
        "createTask" => db::with_tx(conn, |tx| create_task(tx, p)),
        "updateTask" => db::with_tx(conn, |tx| update_task(tx, p)),
        "moveTask" => db::with_tx(conn, |tx| move_task(tx, p)),
        "removeTask" => db::with_tx(conn, |tx| remove_task(tx, p)),
        "convertToTodo" => db::with_tx(conn, |tx| convert_to_todo(tx, p)),
        "convertToSchedule" => db::with_tx(conn, |tx| convert_to_schedule(tx, p)),
        "unlink" => db::with_tx(conn, |tx| unlink(tx, p)),
        // 标签
        "tags" => list_tags(conn),
        "createTag" => db::with_tx(conn, |tx| create_tag(tx, p)),
        "updateTag" => db::with_tx(conn, |tx| update_tag(tx, p)),
        "removeTag" => db::with_tx(conn, |tx| remove_tag(tx, p)),
        other => Err(ApiError::not_migrated(&format!("project:{}", other))),
    }
}
