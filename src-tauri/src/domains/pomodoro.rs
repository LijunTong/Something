// 番茄钟领域：状态机 + 会话记录 + 统计。
//
// 从 electron/services/pomodoro.cjs 移植。计时的权威来源是绝对时间戳 ends_at：
// 运行中按 ends_at 反算剩余秒，进程重启也能接上；渲染层轮询 tick 把到期的
// running 自动推进到 break、break 到期回到 idle。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};

const DAY: i64 = 86_400_000;
const STATUS_DONE: &str = "完成";
const STATUS_INTERRUPTED: &str = "中断";

#[derive(Clone)]
struct Config {
    focus_min: i64,
    short_min: i64,
    long_min: i64,
    long_every: i64,
    goal: i64,
}

impl Default for Config {
    fn default() -> Self {
        Config { focus_min: 25, short_min: 5, long_min: 15, long_every: 4, goal: 4 }
    }
}

impl Config {
    fn to_json(&self) -> Value {
        json!({
            "focusMin": self.focus_min,
            "shortMin": self.short_min,
            "longMin": self.long_min,
            "longEvery": self.long_every,
            "goal": self.goal,
        })
    }
}

#[derive(Clone)]
struct State {
    phase: String,
    remain_sec: i64,
    round: i64,
    task_id: Option<String>,
    ends_at: Option<i64>,
    planned_sec: i64,
}

impl State {
    fn to_json(&self) -> Value {
        json!({
            "phase": self.phase.clone(),
            "remainSec": self.remain_sec,
            "round": self.round,
            "taskId": self.task_id.clone(),
            "endsAt": self.ends_at,
            "plannedSec": self.planned_sec,
        })
    }
}

/// 配置存放在 app_setting(key='pomodoro') 的 JSON 里，缺字段用默认值补齐。
fn cfg(conn: &Connection) -> Result<Config, ApiError> {
    let mut c = Config::default();
    let Some(row) = db::query_one(conn, "SELECT value FROM app_setting WHERE key = ?", &[json!("pomodoro")])? else {
        return Ok(c);
    };
    let Some(text) = row.get("value").and_then(Value::as_str) else { return Ok(c) };
    let Ok(saved) = serde_json::from_str::<Value>(text) else { return Ok(c) };
    if let Some(v) = db::i64v(&saved, "focusMin") {
        c.focus_min = v;
    }
    if let Some(v) = db::i64v(&saved, "shortMin") {
        c.short_min = v;
    }
    if let Some(v) = db::i64v(&saved, "longMin") {
        c.long_min = v;
    }
    if let Some(v) = db::i64v(&saved, "longEvery") {
        c.long_every = v;
    }
    if let Some(v) = db::i64v(&saved, "goal") {
        c.goal = v;
    }
    Ok(c)
}

fn save_cfg(conn: &Connection, patch: &Value) -> Result<Value, ApiError> {
    let mut c = cfg(conn)?;
    if let Some(v) = db::i64v(patch, "focusMin") {
        c.focus_min = v;
    }
    if let Some(v) = db::i64v(patch, "shortMin") {
        c.short_min = v;
    }
    if let Some(v) = db::i64v(patch, "longMin") {
        c.long_min = v;
    }
    if let Some(v) = db::i64v(patch, "longEvery") {
        c.long_every = v;
    }
    if let Some(v) = db::i64v(patch, "goal") {
        c.goal = v;
    }
    let text = c.to_json().to_string();
    db::exec(conn, "INSERT OR REPLACE INTO app_setting (key,value) VALUES (?,?)", &[json!("pomodoro"), json!(text)])?;
    Ok(c.to_json())
}

fn read_state(conn: &Connection) -> Result<State, ApiError> {
    let c = cfg(conn)?;
    let Some(row) = db::query_one(conn, "SELECT * FROM pomodoro_state WHERE id = 1", &[])? else {
        let focus = c.focus_min * 60;
        return Ok(State {
            phase: "idle".to_string(),
            remain_sec: focus,
            round: 1,
            task_id: None,
            ends_at: None,
            planned_sec: focus,
        });
    };
    let phase = row.get("phase").and_then(Value::as_str).unwrap_or("idle").to_string();
    let round = row.get("round").and_then(Value::as_i64).unwrap_or(1);
    let task_id = row.get("taskId").and_then(Value::as_str).map(|v| v.to_string());
    let ends_at = row.get("endsAt").and_then(Value::as_i64);
    let mut remain = row.get("remainSec").and_then(Value::as_i64).unwrap_or(0);
    // 运行中：按 ends_at 反算剩余，避免 setInterval 漂移
    if phase == "running" {
        if let Some(end) = ends_at {
            remain = (((end - db::now_ms()) as f64) / 1000.0).round() as i64;
            if remain < 0 {
                remain = 0;
            }
        }
    }
    let planned = row.get("plannedSec").and_then(Value::as_i64).unwrap_or(0);
    let planned_sec = if planned != 0 { planned } else { remain };
    Ok(State { phase, remain_sec: remain, round, task_id, ends_at, planned_sec })
}

fn write_state(conn: &Connection, st: &State) -> Result<State, ApiError> {
    // 与源码同样的兜底：plannedSec/endsAt/taskId 的假值落库为 remainSec/NULL/NULL
    let planned = if st.planned_sec != 0 { st.planned_sec } else { st.remain_sec };
    let ends_at = st.ends_at.filter(|v| *v != 0);
    let task_id = st.task_id.as_ref().filter(|v| !v.is_empty()).cloned();
    db::exec(
        conn,
        "INSERT OR REPLACE INTO pomodoro_state (id,phase,remain_sec,round,task_id,ends_at,planned_sec,updated_at) VALUES (1,?,?,?,?,?,?,?)",
        &[
            json!(st.phase.clone()),
            json!(st.remain_sec),
            json!(st.round),
            db::arg(task_id.clone()),
            db::argi(ends_at),
            json!(planned),
            json!(db::now_ms()),
        ],
    )?;
    Ok(State {
        phase: st.phase.clone(),
        remain_sec: st.remain_sec,
        round: st.round,
        task_id,
        ends_at,
        planned_sec: planned,
    })
}

/// 落一条会话记录：实际时长按已走的秒数折算，至少记 1 分钟。
fn finish_session(
    conn: &Connection,
    status: &str,
    task_type: Option<&str>,
    tag: Option<&str>,
    reason: Option<&str>,
) -> Result<(), ApiError> {
    let cur = read_state(conn)?;
    let elapsed_sec = (cur.planned_sec - cur.remain_sec.max(0)).max(0);
    let actual_min = (((elapsed_sec as f64) / 60.0).round() as i64).max(1);
    let started_at = db::now_ms() - elapsed_sec * 1000;
    let planned_min = ((cur.planned_sec as f64) / 60.0).round() as i64;
    db::exec(
        conn,
        "INSERT INTO pomodoro_session (id,task_type,task_id,tag,planned_min,actual_min,started_at,ended_at,status,interrupt_reason) VALUES (?,?,?,?,?,?,?,?,?,?)",
        &[
            json!(db::uid("pomo")),
            json!(task_type.unwrap_or("todo")),
            db::arg(cur.task_id.clone()),
            db::arg(tag.map(|v| v.to_string())),
            json!(planned_min),
            json!(actual_min),
            json!(started_at),
            json!(db::now_ms()),
            json!(status),
            db::arg(reason.map(|v| v.to_string())),
        ],
    )?;
    Ok(())
}

fn start_raw(conn: &Connection, p: &Value) -> Result<State, ApiError> {
    let c = cfg(conn)?;
    let cur = read_state(conn)?;
    let minutes = db::i64v(p, "minutes").unwrap_or(0);
    let paused = cur.phase == "paused";
    let base = if minutes != 0 {
        minutes
    } else if paused {
        ((cur.remain_sec as f64) / 60.0).ceil() as i64
    } else {
        c.focus_min
    };
    let planned = base * 60;
    let remain = if paused { cur.remain_sec } else { planned };
    let mut next = cur.clone();
    next.phase = "running".to_string();
    next.remain_sec = remain;
    next.planned_sec = planned;
    next.ends_at = Some(db::now_ms() + remain * 1000);
    // 只有显式给了 taskId 才改绑定，没给就沿用当前任务
    next.task_id = if p.get("taskId").is_some() { db::s(p, "taskId") } else { cur.task_id.clone() };
    write_state(conn, &next)
}

fn pause_raw(conn: &Connection) -> Result<State, ApiError> {
    let cur = read_state(conn)?;
    if cur.phase != "running" {
        return Ok(cur);
    }
    let end = cur.ends_at.unwrap_or_else(db::now_ms);
    let remain = ((((end - db::now_ms()) as f64) / 1000.0).round() as i64).max(0);
    let mut next = cur;
    next.phase = "paused".to_string();
    next.remain_sec = remain;
    next.ends_at = None;
    write_state(conn, &next)
}

fn resume_raw(conn: &Connection) -> Result<State, ApiError> {
    let cur = read_state(conn)?;
    if cur.phase != "paused" {
        return Ok(cur);
    }
    let mut next = cur;
    next.phase = "running".to_string();
    next.ends_at = Some(db::now_ms() + next.remain_sec * 1000);
    write_state(conn, &next)
}

fn complete_raw(conn: &Connection) -> Result<State, ApiError> {
    let cur = read_state(conn)?;
    let c = cfg(conn)?;
    finish_session(conn, STATUS_DONE, None, None, None)?;
    let every = if c.long_every > 0 { c.long_every } else { 4 };
    let round = cur.round % every + 1;
    let is_long = round == 1;
    let rest_sec = (if is_long { c.long_min } else { c.short_min }) * 60;
    let mut next = cur.clone();
    next.phase = "break".to_string();
    next.remain_sec = rest_sec;
    next.planned_sec = rest_sec;
    next.ends_at = Some(db::now_ms() + rest_sec * 1000);
    next.round = round;
    let saved = write_state(conn, &next)?;
    // 回写待办的专注时长
    if let Some(task_id) = cur.task_id.as_ref().filter(|v| !v.is_empty()) {
        db::exec(
            conn,
            "UPDATE todo SET focus_seconds = focus_seconds + ?, updated_at = ? WHERE id = ?",
            &[json!(cur.planned_sec), json!(db::now_ms()), json!(task_id)],
        )?;
    }
    Ok(saved)
}

fn abandon_raw(conn: &Connection, reason: Option<&str>) -> Result<State, ApiError> {
    let c = cfg(conn)?;
    let cur = read_state(conn)?;
    let why = reason.filter(|v| !v.is_empty()).unwrap_or("其他");
    finish_session(conn, STATUS_INTERRUPTED, None, None, Some(why))?;
    let focus = c.focus_min * 60;
    let mut next = cur;
    next.phase = "idle".to_string();
    next.remain_sec = focus;
    next.planned_sec = focus;
    next.ends_at = None;
    write_state(conn, &next)
}

fn skip_break_raw(conn: &Connection) -> Result<State, ApiError> {
    let c = cfg(conn)?;
    let cur = read_state(conn)?;
    let focus = c.focus_min * 60;
    let mut next = cur;
    next.phase = "idle".to_string();
    next.remain_sec = focus;
    next.planned_sec = focus;
    next.ends_at = None;
    write_state(conn, &next)
}

fn set_task_raw(conn: &Connection, p: &Value) -> Result<State, ApiError> {
    let cur = read_state(conn)?;
    let mut next = cur;
    next.task_id = db::s(p, "taskId");
    write_state(conn, &next)
}

fn tick_raw(conn: &Connection) -> Result<State, ApiError> {
    let cur = read_state(conn)?;
    if cur.phase == "running" {
        if let Some(end) = cur.ends_at {
            if end <= db::now_ms() {
                return complete_raw(conn);
            }
        }
    }
    if cur.phase == "break" {
        if let Some(end) = cur.ends_at {
            if end <= db::now_ms() {
                return skip_break_raw(conn);
            }
        }
    }
    Ok(cur)
}

fn end_for_task_raw(conn: &Connection, task_id: &str) -> Result<Option<State>, ApiError> {
    let cur = read_state(conn)?;
    if cur.task_id.as_deref() != Some(task_id) {
        return Ok(None);
    }
    if cur.phase == "running" || cur.phase == "paused" {
        finish_session(conn, STATUS_INTERRUPTED, None, None, Some("任务已完成"))?;
        let c = cfg(conn)?;
        let focus = c.focus_min * 60;
        let mut next = cur;
        next.phase = "idle".to_string();
        next.remain_sec = focus;
        next.planned_sec = focus;
        next.ends_at = None;
        next.task_id = None;
        return Ok(Some(write_state(conn, &next)?));
    }
    let mut next = cur;
    next.task_id = None;
    Ok(Some(write_state(conn, &next)?))
}

/// 绑定的待办已完成（或被删除）后收尾：专注中/暂停 → 记一条中断并回到待开始；
/// 休息中 → 只解除绑定，让休息照常走完；没绑定这个任务返回 null。
/// 与源码一致，但当前没有调用方（todo 域的完成钩子还没接线）。
#[allow(dead_code)]
fn end_for_task(conn: &Connection, task_id: &str) -> Result<Option<Value>, ApiError> {
    match db::with_tx(conn, |tx| end_for_task_raw(tx, task_id))? {
        Some(st) => Ok(Some(st.to_json())),
        None => Ok(None),
    }
}

/// 本地当日 0 点（毫秒）：时区交给 SQLite 的 localtime，避免手算偏移。
fn local_midnight_ms(conn: &Connection) -> Result<i64, ApiError> {
    Ok(db::scalar_i64(
        conn,
        "SELECT CAST(strftime('%s','now','localtime','start of day','utc') AS INTEGER) * 1000",
        &[],
    )?)
}

fn stats(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let since = match db::i64v(p, "since") {
        Some(v) if v != 0 => v,
        _ => local_midnight_ms(conn)?,
    };
    let rows = db::query(
        conn,
        "SELECT * FROM pomodoro_session WHERE started_at >= ? ORDER BY started_at DESC",
        &[json!(since)],
    )?;
    let total = rows.len() as i64;
    let mut count = 0i64;
    let mut minutes = 0i64;
    let mut interrupted = 0i64;
    for row in &rows {
        let status = row.get("status").and_then(Value::as_str).unwrap_or("");
        if status == STATUS_DONE {
            count += 1;
            minutes += row.get("actualMin").and_then(Value::as_i64).unwrap_or(0);
        } else if status == STATUS_INTERRUPTED {
            interrupted += 1;
        }
    }
    let rate = if total > 0 { (((count as f64) * 100.0) / (total as f64)).round() as i64 } else { 0 };
    Ok(json!({
        "sessions": rows,
        "count": count,
        "minutes": minutes,
        "interrupted": interrupted,
        "rate": rate,
    }))
}

fn week_stats(conn: &Connection) -> Result<Value, ApiError> {
    let base = local_midnight_ms(conn)?;
    let mut out: Vec<Value> = Vec::with_capacity(7);
    for i in (0..7i64).rev() {
        let day_start = base - i * DAY;
        let day_end = day_start + DAY;
        let row = db::query_one(
            conn,
            "SELECT COALESCE(SUM(actual_min),0) AS m, COUNT(*) AS n FROM pomodoro_session WHERE status = '完成' AND started_at >= ? AND started_at < ?",
            &[json!(day_start), json!(day_end)],
        )?;
        let minutes = row.as_ref().and_then(|r| r.get("m")).and_then(Value::as_i64).unwrap_or(0);
        let count = row.as_ref().and_then(|r| r.get("n")).and_then(Value::as_i64).unwrap_or(0);
        out.push(json!({ "date": day_start, "minutes": minutes, "count": count }));
    }
    Ok(Value::Array(out))
}

fn recent(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let raw = (if p.is_number() { p.as_i64() } else { db::i64v(p, "limit") }).unwrap_or(5);
    let limit = if raw == 0 { 5 } else { raw };
    Ok(Value::Array(db::query(
        conn,
        "SELECT * FROM pomodoro_session ORDER BY started_at DESC LIMIT ?",
        &[json!(limit)],
    )?))
}

fn in_tx(conn: &Connection, f: impl FnOnce(&Connection) -> Result<State, ApiError>) -> Result<Value, ApiError> {
    Ok(db::with_tx(conn, f)?.to_json())
}

pub fn handle(conn: &rusqlite::Connection, method: &str, p: &serde_json::Value) -> Result<serde_json::Value, crate::db::ApiError> {
    match method {
        "state" => Ok(read_state(conn)?.to_json()),
        "start" => in_tx(conn, |tx| start_raw(tx, p)),
        "pause" => in_tx(conn, pause_raw),
        "resume" => in_tx(conn, resume_raw),
        "complete" => in_tx(conn, complete_raw),
        "abandon" => {
            let reason = db::s(p, "reason");
            in_tx(conn, |tx| abandon_raw(tx, reason.as_deref()))
        }
        "skipBreak" => in_tx(conn, skip_break_raw),
        "tick" => in_tx(conn, tick_raw),
        "setTask" => in_tx(conn, |tx| set_task_raw(tx, p)),
        "config" => Ok(cfg(conn)?.to_json()),
        "saveConfig" => db::with_tx(conn, |tx| save_cfg(tx, p)),
        "stats" => stats(conn, p),
        "weekStats" => week_stats(conn),
        "recent" => recent(conn, p),
        other => Err(crate::db::ApiError::not_migrated(&format!("pomodoro:{}", other))),
    }
}

/// 带 AppHandle 的入口：看相位的跃迁决定要不要提醒。
///
/// 番茄钟的「结束」有两种触发路径（点完成、计时到点自动 tick），都发生在 Rust 侧，
/// 在这里统一比对调用前后的 phase，比前端各自埋点更不容易漏。
pub fn handle_with(
    app: &tauri::AppHandle,
    conn: &Connection,
    method: &str,
    p: &Value,
) -> Result<Value, ApiError> {
    let before = read_state(conn).ok();
    let r = handle(conn, method, p)?;
    let after = read_state(conn).ok();
    if let (Some(b), Some(a)) = (before, after) {
        if b.phase != a.phase {
            let copy = match (b.phase.as_str(), a.phase.as_str()) {
                ("running", "break") => {
                    let min = (b.planned_sec / 60).max(1);
                    Some((
                        format!("专注 {} 分钟完成", min),
                        format!("休息 {} 分钟，起来走两步", (a.planned_sec / 60).max(1)),
                    ))
                }
                ("break", "idle") => Some((
                    "休息结束".to_string(),
                    "回到桌前，开始下一轮".to_string(),
                )),
                _ => None,
            };
            if let Some((title, body)) = copy {
                let _ = crate::domains::notify::push(
                    Some(app),
                    conn,
                    &serde_json::json!({
                        "module": "pomodoro",
                        "level": "normal",
                        "title": title,
                        "body": body,
                    }),
                );
            }
        }
    }
    Ok(r)
}
