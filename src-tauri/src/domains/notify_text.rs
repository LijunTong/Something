//! 通知文案：与 electron/services/notifyText.cjs 同口径（时间在前、事项在后）。
//! 时间格式化不引 chrono，用 civil-from-days 手算，`off` 为本地时区偏移毫秒。

pub struct Copy {
    pub level: &'static str,
    pub title: String,
    pub body: Option<String>,
}

const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;

/// 1970-01-01 起的天数 → 民用日期（Howard Hinnant 算法）
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as i64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn parts(ts: i64, off: i64) -> (i64, u32, u32, u32, u32) {
    let local = ts + off;
    let days = local.div_euclid(DAY);
    let rest = local.rem_euclid(DAY);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, (rest / HOUR) as u32, ((rest % HOUR) / 60_000) as u32)
}

pub fn clock(ts: i64, off: i64) -> String {
    let (_, _, _, h, mi) = parts(ts, off);
    format!("{:02}:{:02}", h, mi)
}

pub fn day_text(ts: i64, off: i64) -> String {
    let (_, m, d, _, _) = parts(ts, off);
    format!("{}/{}", m, d)
}

fn hour_text(ts: i64, off: i64) -> String {
    let (_, _, _, h, _) = parts(ts, off);
    format!("{} 点", h)
}

pub fn gap_text(ms: i64) -> String {
    let min = ((ms.abs() as f64) / 60_000.0).round() as i64;
    if min < 1 {
        return "不到 1 分钟".into();
    }
    if min < 60 {
        return format!("{} 分钟", min);
    }
    let h = min / 60;
    let m = min % 60;
    if h < 24 {
        return if m != 0 {
            format!("{} 小时 {} 分钟", h, m)
        } else {
            format!("{} 小时", h)
        };
    }
    format!("{} 天", ((h as f64) / 24.0).round() as i64)
}

fn place_suffix(place: Option<&str>) -> String {
    match place {
        Some(p) if !p.is_empty() => format!(" · {}", p),
        _ => String::new(),
    }
}

fn join_bits(bits: Vec<Option<String>>) -> Option<String> {
    let v: Vec<String> = bits.into_iter().flatten().filter(|s| !s.trim().is_empty()).collect();
    if v.is_empty() {
        None
    } else {
        Some(v.join(" · "))
    }
}

pub fn schedule_reminder(title: &str, start_at: i64, place: Option<&str>, t: i64, off: i64) -> Copy {
    let start_in = start_at - t;
    let at = clock(start_at, off);
    let where_ = place_suffix(place);
    let body = Some(format!("{} 开始{}", at, where_));
    if start_in > 60_000 {
        Copy {
            level: if start_in <= HOUR { "strong" } else { "normal" },
            title: format!("还有 {} · {}", gap_text(start_in), title),
            body,
        }
    } else {
        Copy { level: "strong", title: format!("到点了 · {}", title), body }
    }
}

pub fn schedule_today(title: &str, start_at: i64, place: Option<&str>, off: i64) -> Copy {
    Copy {
        level: "normal",
        title: format!("今天 · {}", title),
        body: Some(format!("{} 开始{}", clock(start_at, off), place_suffix(place))),
    }
}

pub fn todo_due(title: &str, due_at: i64, t: i64, off: i64) -> Copy {
    let left = due_at - t;
    if left > 60_000 {
        Copy {
            level: "strong",
            title: format!("还有 {}截止 · {}", gap_text(left), title),
            body: Some(format!("{} 前完成", clock(due_at, off))),
        }
    } else if left > 0 {
        Copy {
            level: "strong",
            title: format!("快截止了 · {}", title),
            body: Some(format!("{} 前完成", clock(due_at, off))),
        }
    } else if left > -60_000 {
        Copy {
            level: "strong",
            title: format!("到点了 · {}", title),
            body: Some(format!("原定 {} 完成", clock(due_at, off))),
        }
    } else {
        Copy {
            level: "strong",
            title: format!("逾期 {} · {}", gap_text(left), title),
            body: Some(format!("原定 {} 完成", clock(due_at, off))),
        }
    }
}

pub fn parcel(
    company: &str,
    status: &str,
    pickup_code: Option<&str>,
    station: Option<&str>,
    eta_at: i64,
    updated_at: i64,
    t: i64,
    off: i64,
) -> Copy {
    let (lead, level) = match status {
        "派送中" => ("正在派送", "normal"),
        "待取件" => ("到驿站了", "strong"),
        "已签收" => ("已签收", "normal"),
        other => (other, "normal"),
    };
    let mut bits: Vec<Option<String>> = Vec::new();
    if status == "待取件" {
        if let Some(c) = pickup_code.filter(|s| !s.is_empty()) {
            bits.push(Some(format!("取件码 {}", c)));
        }
        bits.push(Some(station.filter(|s| !s.is_empty()).unwrap_or("驿站").to_string()));
    } else if status == "已签收" {
        bits.push(Some(format!(
            "签收于 {}",
            day_text(if updated_at > 0 { updated_at } else { t }, off)
        )));
        if let Some(s) = station.filter(|s| !s.is_empty()) {
            bits.push(Some(s.to_string()));
        }
    } else {
        if let Some(s) = station.filter(|s| !s.is_empty()) {
            bits.push(Some(s.to_string()));
        }
        if eta_at > 0 {
            bits.push(Some(format!("预计 {} 送达", day_text(eta_at, off))));
        }
    }
    Copy {
        level,
        title: format!("{} · {}", lead, company),
        body: join_bits(bits),
    }
}

pub fn mail_digest(count: i64, latest: i64, t: i64, off: i64) -> Copy {
    Copy {
        level: if count >= 3 { "strong" } else { "normal" },
        title: format!("{} 封重要邮件还没读", count),
        body: if latest > 0 {
            Some(format!(
                "最近一封 {}",
                if t - latest < DAY { clock(latest, off) } else { day_text(latest, off) }
            ))
        } else {
            None
        },
    }
}

/// 天气预警文案（导出供 weather 域复用）
pub fn weather_alert(title: &str, level: Option<&str>, text: Option<&str>) -> Copy {
    let body = join_bits(vec![
        level.map(|s| s.trim().to_string()),
        text.map(|s| s.trim().to_string()),
    ])
    .map(|s| if s.chars().count() > 120 { s.chars().take(120).collect() } else { s });
    Copy { level: "strong", title: title.to_string(), body }
}

#[allow(dead_code)]
pub fn hour_label(ts: i64, off: i64) -> String {
    hour_text(ts, off)
}
