//! 周期报告：日报 / 周报 / 月报。
//!
//! 规则对齐工作站（work-station）的报告页：
//! - 自动汇总写进 `auto_markdown`，人工补充写进 `manual_text`，两者一直分开存；
//! - 重新汇总只重算 `auto_markdown`，人工内容原地保留；
//! - 导出时拼成 `final_markdown` 落盘（数据目录下的 exports/），不覆盖人工补充。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::Path;

const KIND: [&str; 3] = ["daily", "weekly", "monthly"];
const DAY: i64 = 86_400_000;

fn s_of(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn pick_kind(p: &Value) -> Result<String, ApiError> {
    let kind = s_of(p.get("kind"));
    let kind = if kind.is_empty() { "daily".to_string() } else { kind };
    if !KIND.contains(&kind.as_str()) {
        return Err(ApiError::invalid(format!("报告类型只能是 daily / weekly / monthly：{}", kind)));
    }
    Ok(kind)
}

fn day_start_ms(conn: &Connection) -> i64 {
    // 本地零点：now 减去「今天已经过去的毫秒数」
    let passed = db::scalar_i64(
        conn,
        "SELECT CAST((julianday('now','localtime') - julianday('now','localtime','start of day')) * 86400000 AS INTEGER)",
        &[],
    )
    .unwrap_or(0);
    db::now_ms() - passed
}

/// 本机时区偏移（毫秒）。SQLite 的 strftime 没有 %z，用「本地时间 - UTC 时间」求差，
/// 再四舍五入到分钟，避免夏令时/浮点误差把日期推过零点。
fn local_offset_ms(conn: &Connection) -> i64 {
    let raw = db::scalar_i64(
        conn,
        "SELECT CAST(ROUND((julianday('now','localtime') - julianday('now')) * 1440) AS INTEGER)",
        &[],
    )
    .unwrap_or(0);
    raw * 60_000
}

/// 民用日期 → 1970-01-01 起的天数（`civil_from_days` 的逆运算）
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn weekday_monday_offset(conn: &Connection) -> i64 {
    // %w：周日=0 … 周六=6；换算成「距本周一几天」
    let w = db::scalar_i64(conn, "SELECT CAST(strftime('%w','now','localtime') AS INTEGER)", &[]).unwrap_or(0);
    (w + 6) % 7
}

fn day_of_month(conn: &Connection) -> i64 {
    db::scalar_i64(conn, "SELECT CAST(strftime('%d','now','localtime') AS INTEGER)", &[]).unwrap_or(1)
}

/// 计算周期边界（本地零点，毫秒），返回 (start, end, label)
fn period_of(conn: &Connection, kind: &str, anchor: Option<i64>) -> (i64, i64, String) {
    let off = local_offset_ms(conn);
    let today = match anchor {
        Some(ms) if ms > 0 => {
            let start = day_start_ms(conn);
            let back = ((db::now_ms() - start) / DAY).max(0) * DAY;
            ms - (ms - (start - back)).rem_euclid(DAY)
        }
        _ => day_start_ms(conn),
    };
    match kind {
        "weekly" => {
            let start = today - weekday_monday_offset(conn) * DAY;
            (start, start + 7 * DAY, day_text_at(start, off))
        }
        "monthly" => {
            let start = today - (day_of_month(conn) - 1) * DAY;
            // 结束边界取「下个月 1 日 00:00」，不用 31 天近似（2 月会多算）
            let (y, m, _) = crate::domains::notify_text::civil_from_days((start + off).div_euclid(DAY));
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let end = days_from_civil(ny, nm, 1) * DAY - off;
            (start, end, day_text_at(start, off)[0..7].to_string())
        }
        _ => (today, today + DAY, day_text_at(today, off)),
    }
}

/// 毫秒时间戳 → 本地 YYYY-MM-DD（与报告周期同一套时区口径）
fn day_text_at(ms: i64, off: i64) -> String {
    let days = (ms + off).div_euclid(DAY);
    let (y, m, d) = crate::domains::notify_text::civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

/// 完成时间统一带日期：「11月22日 14:42」
fn md_hm_at(ms: i64, off: i64) -> String {
    let days = (ms + off).div_euclid(DAY);
    let (_, m, d) = crate::domains::notify_text::civil_from_days(days);
    format!("{}月{}日 {}", m, d, crate::domains::notify_text::clock(ms, off))
}

/// 自动汇总：把周期内「做了什么」整理成 Markdown
fn build_auto(conn: &Connection, kind: &str, start: i64, end: i64, label: &str) -> Result<String, ApiError> {
    let kind_cn = match kind {
        "weekly" => "周报",
        "monthly" => "月报",
        _ => "日报",
    };
    let off = local_offset_ms(conn);
    let mut out = String::new();
    out.push_str(&format!("# {} · {}\n\n", kind_cn, label));

    let done_todo = db::query(
        conn,
        "SELECT title, done_at FROM todo WHERE status = '已完成' AND done_at >= ? AND done_at < ? ORDER BY done_at ASC",
        &[json!(start), json!(end)],
    )?;
    let done_task = db::query(
        conn,
        "SELECT t.title AS title, p.name AS project_name, t.completed_at AS completed_at \
         FROM project_task t JOIN project p ON p.id = t.project_id \
         WHERE t.status = '已完成' AND t.completed_at >= ? AND t.completed_at < ? AND t.todo_id IS NULL \
         ORDER BY t.completed_at ASC",
        &[json!(start), json!(end)],
    )?;
    let new_todo = db::scalar_i64(
        conn,
        "SELECT COUNT(*) FROM todo WHERE created_at >= ? AND created_at < ?",
        &[json!(start), json!(end)],
    )?;
    let new_project = db::scalar_i64(
        conn,
        "SELECT COUNT(*) FROM project WHERE created_at >= ? AND created_at < ?",
        &[json!(start), json!(end)],
    )?;
    let schedule_n = db::scalar_i64(
        conn,
        "SELECT COUNT(*) FROM schedule WHERE start_at >= ? AND start_at < ?",
        &[json!(start), json!(end)],
    )?;
    let (pomo_n, pomo_min) = match db::query_one(
        conn,
        "SELECT COUNT(*) AS n, COALESCE(SUM(actual_min),0) AS m FROM pomodoro_session \
         WHERE status = '完成' AND started_at >= ? AND started_at < ?",
        &[json!(start), json!(end)],
    )? {
        Some(r) => (
            r.get("n").and_then(|v| v.as_i64()).unwrap_or(0),
            r.get("m").and_then(|v| v.as_i64()).unwrap_or(0),
        ),
        None => (0, 0),
    };

    // 概览只写本周期真实发生的量，0 项不占一行
    out.push_str("## 概览\n\n");
    let done_total = done_todo.len() + done_task.len();
    let mut overview = String::new();
    if done_total > 0 {
        overview.push_str(&format!(
            "- 完成任务 {} 条（待办 {}，项目 {}）\n",
            done_total,
            done_todo.len(),
            done_task.len()
        ));
    }
    if new_todo > 0 {
        overview.push_str(&format!("- 新增待办 {} 条\n", new_todo));
    }
    if new_project > 0 {
        overview.push_str(&format!("- 新增项目 {} 个\n", new_project));
    }
    if schedule_n > 0 {
        overview.push_str(&format!("- 日程 {} 项\n", schedule_n));
    }
    if pomo_n > 0 {
        overview.push_str(&format!("- 专注 {} 段，共 {} 分钟\n", pomo_n, pomo_min));
    }
    if overview.is_empty() {
        overview.push_str("- 本周期没有新的完成记录\n");
    }
    out.push_str(&overview);
    out.push('\n');

    if !done_todo.is_empty() || !done_task.is_empty() {
        out.push_str("## 完成的任务\n\n");
        for r in &done_todo {
            out.push_str(&format!(
                "- {} · {}\n",
                s_of(r.get("title")),
                md_hm_at(r.get("doneAt").and_then(|v| v.as_i64()).unwrap_or(0), off)
            ));
        }
        for r in &done_task {
            out.push_str(&format!(
                "- {} · {}（{}）\n",
                s_of(r.get("title")),
                md_hm_at(r.get("completedAt").and_then(|v| v.as_i64()).unwrap_or(0), off),
                s_of(r.get("projectName"))
            ));
        }
        out.push('\n');
    }

    // 专注按项目聚合（番茄钟靠 project_task.todo_id 关联项目）
    let focus = db::query(
        conn,
        "SELECT p.name AS name, SUM(ps.actual_min) AS minutes FROM pomodoro_session ps \
         JOIN project_task pt ON pt.todo_id = ps.task_id JOIN project p ON p.id = pt.project_id \
         WHERE ps.status = '完成' AND ps.started_at >= ? AND ps.started_at < ? \
         GROUP BY p.id ORDER BY minutes DESC",
        &[json!(start), json!(end)],
    )?;
    if !focus.is_empty() {
        out.push_str("## 时间分布\n\n");
        for r in &focus {
            out.push_str(&format!(
                "- {}：{} 分钟\n",
                s_of(r.get("name")),
                r.get("minutes").and_then(|v| v.as_i64()).unwrap_or(0)
            ));
        }
        out.push('\n');
    }

    // 逾期未完成：报告里列 5 条，提醒「还没闭环的事」；没有就不占篇幅
    let now = db::now_ms();
    let overdue = db::query(
        conn,
        "SELECT t.title AS title, p.name AS project_name, t.due_at AS due_at FROM project_task t \
         JOIN project p ON p.id = t.project_id \
         WHERE t.due_at IS NOT NULL AND t.due_at < ? AND t.status IN ('待办','进行中','已阻塞') \
         ORDER BY t.due_at ASC LIMIT 5",
        &[json!(now)],
    )?;
    if !overdue.is_empty() {
        out.push_str("## 未完成（逾期）\n\n");
        for r in &overdue {
            out.push_str(&format!(
                "- {}（{}，原定 {}）\n",
                s_of(r.get("title")),
                s_of(r.get("projectName")),
                day_text_at(r.get("dueAt").and_then(|v| v.as_i64()).unwrap_or(0), off)
            ));
        }
        out.push('\n');
    }

    // 下一步计划：按周期看下一段时间内要做的项目任务（日报明日 / 周报下周 / 月报下月）
    let (plan_title, plan_end) = match kind {
        "weekly" => ("下周计划", end + 7 * DAY),
        "monthly" => {
            let today = day_text_at(end, off);
            let mut parts = today.split('-');
            let y: i64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1970);
            let m: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
            let (ny, nm) = if m >= 12 { (y + 1, 1) } else { (y, m + 1) };
            let days = days_from_civil(ny, nm, 1) - days_from_civil(y, m, 1);
            ("下月计划", end + days * DAY)
        }
        _ => ("明日工作", end + DAY),
    };
    let planned = db::query(
        conn,
        "SELECT t.title AS title, p.name AS project_name, t.due_at AS due_at FROM project_task t \
         JOIN project p ON p.id = t.project_id \
         WHERE t.due_at IS NOT NULL AND t.due_at >= ? AND t.due_at < ? AND t.status IN ('待办','进行中','已阻塞') \
         ORDER BY t.due_at ASC LIMIT 10",
        &[json!(end), json!(plan_end)],
    )?;
    if !planned.is_empty() {
        out.push_str(&format!("## {}\n\n", plan_title));
        for r in &planned {
            out.push_str(&format!(
                "- {}（{}，{}）\n",
                s_of(r.get("title")),
                s_of(r.get("projectName")),
                day_text_at(r.get("dueAt").and_then(|v| v.as_i64()).unwrap_or(0), off)
            ));
        }
        out.push('\n');
    }
    Ok(out)
}

fn row_of(conn: &Connection, id: &str) -> Result<Value, ApiError> {
    db::query_one(conn, "SELECT * FROM report WHERE id = ?", &[json!(id)])?
        .ok_or_else(|| ApiError::not_found("报告"))
}

/// 生成或重算：同类型同周期只留一份，人工补充原样保留
fn generate(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let kind = pick_kind(p)?;
    let anchor = db::i64v(p, "anchor");
    let (start, end, label) = period_of(conn, &kind, anchor);
    let auto = build_auto(conn, &kind, start, end, &label)?;
    let t = db::now_ms();
    let existing: Option<String> = db::query_one(
        conn,
        "SELECT id FROM report WHERE kind = ? AND period_start = ?",
        &[json!(kind), json!(label)],
    )?
    .map(|r| s_of(r.get("id")));
    let id = match existing {
        Some(id) if !id.is_empty() => {
            db::exec(
                conn,
                "UPDATE report SET period_end = ?, auto_markdown = ?, updated_at = ? WHERE id = ?",
                &[json!(label), json!(auto), json!(t), json!(id.clone())],
            )?;
            id
        }
        _ => {
            let id = db::uid("rpt");
            db::exec(
                conn,
                "INSERT INTO report (id,kind,period_start,period_end,auto_markdown,manual_text,final_markdown,created_at,updated_at) \
                 VALUES (?,?,?,?,?,?,NULL,?,?)",
                &[
                    json!(id.clone()),
                    json!(kind),
                    json!(label),
                    json!(label),
                    json!(auto),
                    json!(""),
                    json!(t),
                    json!(t),
                ],
            )?;
            id
        }
    };
    row_of(conn, &id)
}

fn update(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    if id.is_empty() {
        return Err(ApiError::invalid("缺少报告 id"));
    }
    row_of(conn, &id)?;
    let mut sets: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    for (key, col) in [("manualText", "manual_text"), ("finalMarkdown", "final_markdown")] {
        if let Some(v) = p.get(key) {
            sets.push(format!("{} = ?", col));
            args.push(if v.is_null() { Value::Null } else { json!(v.as_str().unwrap_or("")) });
        }
    }
    if sets.is_empty() {
        return row_of(conn, &id);
    }
    sets.push("updated_at = ?".to_string());
    args.push(json!(db::now_ms()));
    args.push(json!(id.clone()));
    db::exec(conn, &format!("UPDATE report SET {} WHERE id = ?", sets.join(", ")), &args)?;
    row_of(conn, &id)
}

fn list(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let kind = s_of(p.get("kind"));
    let limit = p.get("limit").and_then(|v| v.as_i64()).unwrap_or(40).clamp(1, 200);
    let rows = if kind.is_empty() {
        db::query(
            conn,
            "SELECT id, kind, period_start, period_end, manual_text, updated_at FROM report ORDER BY period_start DESC LIMIT ?",
            &[json!(limit)],
        )?
    } else {
        db::query(
            conn,
            "SELECT id, kind, period_start, period_end, manual_text, updated_at FROM report WHERE kind = ? ORDER BY period_start DESC LIMIT ?",
            &[json!(kind), json!(limit)],
        )?
    };
    Ok(json!({ "items": rows }))
}

fn remove(conn: &Connection, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    db::exec(conn, "DELETE FROM report WHERE id = ?", &[json!(id)])?;
    Ok(json!(true))
}

/// 导出：把自动汇总 + 人工补充拼成一份 Markdown，写到数据目录 exports/
fn export(conn: &Connection, data_dir: &Path, p: &Value) -> Result<Value, ApiError> {
    let id = s_of(p.get("id"));
    let row = row_of(conn, &id)?;
    let auto = s_of(row.get("autoMarkdown"));
    let manual = s_of(row.get("manualText"));
    let mut text = auto.clone();
    if !manual.is_empty() {
        text.push_str("## 补充\n\n");
        text.push_str(&manual);
        if !manual.ends_with('\n') {
            text.push('\n');
        }
    }
    let dir = data_dir.join("exports");
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("EXPORT_FAILED", &format!("建目录失败：{}", e)))?;
    let kind = s_of(row.get("kind"));
    let label = s_of(row.get("periodStart"));
    let name = format!("{}-{}.md", if kind.is_empty() { "report" } else { &kind }, if label.is_empty() { &id } else { &label });
    let path = dir.join(&name);
    std::fs::write(&path, &text).map_err(|e| ApiError::new("EXPORT_FAILED", &format!("写文件失败：{}", e)))?;
    db::exec(
        conn,
        "UPDATE report SET final_markdown = ?, updated_at = ? WHERE id = ?",
        &[json!(text), json!(db::now_ms()), json!(id)],
    )?;
    // name / dir 一起回给前端：导出成功弹窗要显示文件名，并提供「打开目录 / 打开文档」
    Ok(json!({
        "path": path.to_string_lossy(),
        "name": name,
        "dir": dir.to_string_lossy(),
        "markdown": text,
    }))
}

pub fn handle(conn: &Connection, data_dir: &Path, method: &str, p: &Value) -> Result<Value, ApiError> {
    match method {
        "generate" => db::with_tx(conn, |tx| generate(tx, p)),
        "update" => db::with_tx(conn, |tx| update(tx, p)),
        "list" => list(conn, p),
        "get" => row_of(conn, &s_of(p.get("id"))),
        "remove" => db::with_tx(conn, |tx| remove(tx, p)),
        "export" => db::with_tx(conn, |tx| export(tx, data_dir, p)),
        other => Err(ApiError::not_migrated(&format!("report:{}", other))),
    }
}

#[cfg(test)]
mod report_tests {
    use super::*;

    fn temp_db() -> (std::path::PathBuf, Connection) {
        // 沙箱里 %TEMP% 不可写，统一落到 target/ 下
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("tk-report-{}", db::uid("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let (conn, _) = db::open(&dir.join("toolkit.db")).unwrap();
        (dir, conn)
    }

    #[test]
    fn daily_report_generate_keeps_manual_text() {
        let (dir, conn) = temp_db();
        let row = handle(&conn, &dir, "generate", &json!({ "kind": "daily" })).unwrap();
        let id = s_of(row.get("id"));
        assert!(!id.is_empty());
        assert!(s_of(row.get("autoMarkdown")).contains("# 日报"));

        handle(&conn, &dir, "update", &json!({ "id": id, "manualText": "今天手感不错" })).unwrap();
        // 重新汇总只重算自动部分，人工补充不能丢
        let again = handle(&conn, &dir, "generate", &json!({ "kind": "daily" })).unwrap();
        assert_eq!(s_of(again.get("id")), id, "同一天重算应复用同一份报告");
        assert_eq!(s_of(again.get("manualText")), "今天手感不错");

        let exp = handle(&conn, &dir, "export", &json!({ "id": id })).unwrap();
        let text = s_of(exp.get("markdown"));
        assert!(text.contains("## 补充"));
        assert!(text.contains("今天手感不错"));
        let exported = s_of(exp.get("path"));
        let path = std::path::Path::new(&exported);
        assert!(path.exists(), "导出文件应落盘");
        let _ = std::fs::remove_file(path);

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 周期标签必须是本机日期：周报起点是周一、月报是本月的 YYYY-MM。
    /// 之前按 UTC 取日期会整体退一天（周报落到周日、月报落到上个月）。
    #[test]
    fn periods_use_local_calendar() {
        let (dir, conn) = temp_db();
        let week = handle(&conn, &dir, "generate", &json!({ "kind": "weekly" })).unwrap();
        let month = handle(&conn, &dir, "generate", &json!({ "kind": "monthly" })).unwrap();
        let week_start = s_of(week.get("periodStart"));
        let y: i64 = week_start[0..4].parse().unwrap();
        let m: u32 = week_start[5..7].parse().unwrap();
        let d: u32 = week_start[8..10].parse().unwrap();
        // 1970-01-01 是周四：(days + 3) % 7 == 0 即周一
        assert_eq!((days_from_civil(y, m, d) + 3) % 7, 0, "周报应从周一开始，实际 {}", week_start);

        let off = local_offset_ms(&conn);
        let (ty, tm, _) = crate::domains::notify_text::civil_from_days((db::now_ms() + off).div_euclid(DAY));
        let expect_month = format!("{:04}-{:02}", ty, tm);
        assert_eq!(s_of(month.get("periodStart")), expect_month, "月报应归到本月");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn weekly_and_monthly_periods_differ() {
        let (dir, conn) = temp_db();
        let day = handle(&conn, &dir, "generate", &json!({ "kind": "daily" })).unwrap();
        let week = handle(&conn, &dir, "generate", &json!({ "kind": "weekly" })).unwrap();
        let month = handle(&conn, &dir, "generate", &json!({ "kind": "monthly" })).unwrap();
        let a = s_of(day.get("periodStart"));
        let b = s_of(week.get("periodStart"));
        let c = s_of(month.get("periodStart"));
        assert_eq!(a.len(), 10);
        assert!(b <= a, "周报起点不晚于当天");
        assert_eq!(c.len(), 7, "月报按 YYYY-MM 归档");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
