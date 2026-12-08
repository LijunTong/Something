//! 新邮件提醒：邮件自动同步落库后，按通知设置补一条「收到新邮件」的提醒。
//!
//! 以前只有「未读且被规则标成重要」的邮件才会在通知中心派生一条汇总
//! （见 `notification::derived` 里的 `mail:important`），普通新邮件既不出浮层也不出
//! 系统 toast，于是用户看到「有新邮件但没有通知」。这里在同步之后补一次通知，
//! 通道判断（应用内浮层 / 系统 toast、免打扰、模块开关、隐私摘要）仍交给
//! `notify::push`，去重也复用它那套 12 小时窗口。
//!
//! 口径与托盘/首页邮件卡一致：只算**启用账户收件箱**里、水位之后到达的未读邮件，
//! 已发送/草稿/垃圾箱里同步下来的「未读」不会把用户吓一跳。
use crate::db::{self, ApiError};
use rusqlite::Connection;
use serde_json::json;

/// 同步前的水位：库里当前最大的 sent_at。
///
/// 同步后只把晚于它的邮件算作「这一轮新到的」，避免把历史未读邮件重复提醒一遍。
pub fn watermark(conn: &Connection) -> i64 {
    db::scalar_i64(conn, "SELECT COALESCE(MAX(sent_at), 0) FROM mail", &[]).unwrap_or(0)
}

const NEW_MAIL_SQL: &str = "SELECT m.id, m.from_name, m.from_addr, m.subject FROM mail m \
     JOIN mail_folder fo ON fo.id = m.folder_id \
     WHERE m.read = 0 AND m.sent_at > ? AND fo.kind = 'inbox' \
     ORDER BY m.sent_at DESC";

fn txt(v: &serde_json::Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

/// 截断长主题，避免通知里出现整段转发标题。
fn short(text: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// 推一条新邮件提醒；返回是否真的推了。
///
/// `app` 为 None 时只落库（单元测试），推送通道由 `notify::push` 按设置判断。
pub fn notify_new(app: Option<&tauri::AppHandle>, conn: &Connection, since: i64) -> Result<bool, ApiError> {
    // 首次同步没有水位：整箱历史邮件不该全部提醒一遍。
    if since <= 0 {
        return Ok(false);
    }
    let rows = db::query(conn, &format!("{NEW_MAIL_SQL} LIMIT 5"), &[db::argi(Some(since))])?;
    let Some(first) = rows.first() else {
        return Ok(false);
    };
    let total = db::scalar_i64(
        conn,
        "SELECT COUNT(*) FROM mail m JOIN mail_folder fo ON fo.id = m.folder_id \
         WHERE m.read = 0 AND m.sent_at > ? AND fo.kind = 'inbox'",
        &[db::argi(Some(since))],
    )
    .unwrap_or(rows.len() as i64)
    .max(1);

    let from = {
        let name = txt(first, "fromName");
        if name.is_empty() {
            let addr = txt(first, "fromAddr");
            if addr.is_empty() { "未知发件人".to_string() } else { addr }
        } else {
            name
        }
    };
    let subject = {
        let s = txt(first, "subject");
        if s.is_empty() { "（无主题）".to_string() } else { short(&s, 60) }
    };
    let id = format!("mail:new:{}", txt(first, "id"));
    let (title, body) = if total == 1 {
        (format!("新邮件：{}", subject), format!("{} 发来", from))
    } else {
        (
            format!("收到 {} 封新邮件", total),
            format!("{} · {}（等 {} 封）", from, subject, total),
        )
    };
    crate::domains::notify::push(
        app,
        conn,
        &json!({ "module": "mail", "id": id, "title": title, "body": body, "level": "normal" }),
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (std::path::PathBuf, Connection) {
        // 沙箱里 %TEMP%（AppData）不可写，测试目录放到项目 target 下（与项目模块测试同套路）。
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("tk-mailnotify-{}", db::uid("t")));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let (conn, _applied) = db::open(&dir.join("toolkit.db")).expect("开临时库");
        (dir, conn)
    }

    fn seed(conn: &Connection) {
        db::exec(
            conn,
            "INSERT INTO mail_account (id,alias,email,enabled) VALUES ('acc1','工作','me@example.com',1)",
            &[],
        )
        .expect("建账户");
        db::exec(
            conn,
            "INSERT INTO mail_folder (id,account_id,name,kind) VALUES ('f-in','acc1','收件箱','inbox'),('f-sent','acc1','已发送','sent')",
            &[],
        )
        .expect("建文件夹");
    }

    fn add_mail(conn: &Connection, id: &str, folder: &str, sent_at: i64, read: i64, from: &str, subject: &str) {
        db::exec(
            conn,
            "INSERT INTO mail (id,account_id,folder_id,from_name,from_addr,subject,sent_at,read) \
             VALUES (?,?,?,?,?,?,?,?)",
            &[
                db::arg(Some(id.to_string())),
                db::arg(Some("acc1".to_string())),
                db::arg(Some(folder.to_string())),
                db::arg(Some(from.to_string())),
                db::arg(Some("someone@example.com".to_string())),
                db::arg(Some(subject.to_string())),
                db::argi(Some(sent_at)),
                db::argi(Some(read)),
            ],
        )
        .expect("写邮件");
    }

    fn notice_count(conn: &Connection) -> i64 {
        db::scalar_i64(conn, "SELECT COUNT(*) FROM notification WHERE module = 'mail'", &[]).unwrap_or(0)
    }

    #[test]
    fn notifies_only_new_inbox_mail() {
        let (_dir, conn) = temp_db();
        seed(&conn);
        add_mail(&conn, "old1", "f-in", 1000, 0, "老王", "旧邮件");
        let before = watermark(&conn);
        assert_eq!(before, 1000);

        // 水位之后：收件箱两封 + 已发送一封（不该提醒）
        add_mail(&conn, "new1", "f-in", 2000, 0, "张三", "周报提交");
        add_mail(&conn, "new2", "f-in", 1800, 0, "李四", "会议改期");
        add_mail(&conn, "sent1", "f-sent", 2100, 0, "我", "我发出去的");

        let pushed = notify_new(None, &conn, before).expect("推送");
        assert!(pushed, "有新邮件时要推一条");
        assert_eq!(notice_count(&conn), 1, "只落一条聚合提醒");

        let row = db::query_one(&conn, "SELECT title, body FROM notification WHERE module = 'mail'", &[])
            .unwrap()
            .expect("通知行");
        assert_eq!(row.get("title").and_then(|v| v.as_str()), Some("收到 2 封新邮件"));
        let body = row.get("body").and_then(|v| v.as_str()).unwrap_or("");
        assert!(body.contains("张三"), "正文带最新发件人：{body}");
        assert!(body.contains("周报提交"), "正文带最新主题：{body}");
        assert!(!body.contains("我发出去的"), "已发送不计入");

        // 同一批邮件重复调用：去重后不新增
        let again = notify_new(None, &conn, before).expect("再推");
        assert!(again, "去重发生在通道层，函数本身仍尝试推");
        assert_eq!(notice_count(&conn), 1, "去重后通知中心不重复");
    }

    #[test]
    fn first_sync_does_not_blast_history() {
        let (_dir, conn) = temp_db();
        seed(&conn);
        assert_eq!(watermark(&conn), 0, "空库水位为 0");
        add_mail(&conn, "a", "f-in", 1000, 0, "老王", "历史未读");
        assert!(!notify_new(None, &conn, 0).expect("首同步不推"), "首同步没有水位，不应提醒");
        assert_eq!(notice_count(&conn), 0);
    }

    #[test]
    fn read_mail_after_watermark_is_ignored() {
        let (_dir, conn) = temp_db();
        seed(&conn);
        add_mail(&conn, "old", "f-in", 1000, 0, "老王", "旧邮件");
        add_mail(&conn, "new-read", "f-in", 2000, 1, "张三", "已读跳过");
        assert!(!notify_new(None, &conn, watermark(&conn)).expect("推"), "新邮件但已读，不提醒");
        assert_eq!(notice_count(&conn), 0);
    }
}
