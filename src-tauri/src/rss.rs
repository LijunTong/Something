// RSS 2.0 / Atom 的最小解析器（对齐 electron/services/feed.cjs 的 parseFeedItems）。
// 只做字符串处理，不引 XML 库，保证二进制体积不动。
use crate::net;

pub const FETCH_USER_AGENT: &str = "Something/1.0 (local RSS reader)";
pub const MAX_ITEMS_PER_FETCH: usize = 50;

pub struct FeedItem {
    pub key: String,
    pub title: String,
    pub link: Option<String>,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub content: Option<String>,
    pub html: String,
    pub published_at: i64,
}

/// 解码常见 XML/HTML 实体。
pub fn decode_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let end = match rest.find(';') {
            Some(i) if i <= 10 => i,
            _ => {
                out.push('&');
                rest = &rest[1..];
                continue;
            }
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse::<u32>().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 去标签取纯文本：块级标签转换行，行内标签删掉。
pub fn strip_html(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut text = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if matches!(name.as_str(), "p" | "br" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "tr" | "blockquote") {
                    text.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => text.push(ch),
        }
    }
    let decoded = decode_xml(&text);
    let mut out = String::with_capacity(decoded.len());
    let mut last_nl = false;
    for ch in decoded.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            if last_nl {
                continue;
            }
            last_nl = true;
            out.push('\n');
        } else {
            if ch == ' ' || ch == '\t' {
                if out.ends_with(' ') || out.is_empty() {
                    continue;
                }
            }
            last_nl = false;
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// 纯文本按行分段（阅读器正文用）。
pub fn plain_to_paragraphs(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim();
        if !line.is_empty() {
            out.push(line);
        }
    }
    out.join("\n\n")
}

/// 正文 HTML 是否"成块"（有段落/图片/换行），否则留空让前端按纯文本分段。
fn usable_html(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("<p")
        || lower.contains("<div")
        || lower.contains("<br")
        || lower.contains("<img")
        || lower.contains("<ul")
        || lower.contains("<h1")
        || lower.contains("<blockquote")
    {
        return trimmed.to_string();
    }
    String::new()
}

/// 取片段里第一个命名字段的原始文本（兼容属性与 CDATA）。
fn pick_field(block: &str, names: &[&str]) -> String {
    let lower = block.to_ascii_lowercase();
    for name in names {
        let open_pat = format!("<{}", name);
        let close_pat = format!("</{}>", name);
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(&open_pat) {
            let start_open = search_from + rel;
            if let Some(gt_rel) = block[start_open..].find('>') {
                let body_start = start_open + gt_rel + 1;
                if let Some(close_rel) = lower[body_start..].find(&close_pat) {
                    let raw = &block[body_start..body_start + close_rel];
                    let cleaned = raw.trim();
                    let cleaned = cleaned
                        .strip_prefix("<![CDATA[")
                        .and_then(|s| s.strip_suffix("]]>"))
                        .unwrap_or(cleaned)
                        .trim();
                    if !cleaned.is_empty() {
                        return cleaned.to_string();
                    }
                }
            }
            search_from = start_open + open_pat.len();
        }
    }
    String::new()
}

fn pick_link(block: &str) -> String {
    let plain = pick_field(block, &["link"]);
    if !plain.is_empty() {
        return decode_xml(&plain);
    }
    // Atom: <link href="..."/>
    let lower = block.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<link") {
        let start = from + rel;
        let end = match block[start..].find('>') {
            Some(i) => start + i,
            None => break,
        };
        let tag = &block[start..end];
        for key in ["href=\"", "href='"] {
            if let Some(hi) = tag.to_ascii_lowercase().find(key) {
                let quote = key.as_bytes()[key.len() - 1] as char;
                let val_start = hi + key.len();
                if let Some(val_end_rel) = tag[val_start..].find(quote) {
                    let value = &tag[val_start..val_start + val_end_rel];
                    if !value.trim().is_empty() {
                        return decode_xml(value.trim());
                    }
                }
            }
        }
        from = end + 1;
    }
    String::new()
}

/// RSS 用 RFC822、Atom 用 ISO8601；解析失败回退到抓取时间。
fn pick_time(block: &str, fallback: i64) -> i64 {
    let raw = pick_field(block, &["pubDate", "published", "updated", "dc:date"]);
    if raw.is_empty() {
        return fallback;
    }
    parse_rfc822(&raw).or_else(|| parse_iso8601(&raw)).unwrap_or(fallback)
}

fn parse_iso8601(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let days = crate::util::days_from_civil_str(text)?;
    let mut ms = days * 86_400_000;
    if let Some(t) = text.find('T') {
        let time = &text[t + 1..];
        let h: i64 = time.get(0..2)?.parse().ok()?;
        let m: i64 = time.get(3..5)?.parse().ok()?;
        let s: i64 = time.get(6..8).and_then(|x| x.parse().ok()).unwrap_or(0);
        ms += ((h * 3600) + (m * 60) + s) * 1000;
        // 时区偏移（+08:00）
        if let Some(pos) = time.rfind(['+', '-']) {
            let tz = &time[pos..];
            if tz.len() >= 6 {
                let sign = if tz.starts_with('-') { -1 } else { 1 };
                let th: i64 = tz[1..3].parse().unwrap_or(0);
                let tm: i64 = tz[4..6].parse().unwrap_or(0);
                ms -= sign * ((th * 3600) + (tm * 60)) * 1000;
            }
        } else if text.ends_with('Z') || time.ends_with('Z') {
            // 已是 UTC
        }
    }
    Some(ms)
}

/// "Fri, 28 Nov 2026 12:00:00 +0800" / "28 Nov 2026 12:00:00 GMT"
fn parse_rfc822(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let mut parts = text.split_whitespace().collect::<Vec<_>>();
    if parts.first().map(|p| p.ends_with(',')).unwrap_or(false) {
        parts.remove(0);
    }
    if parts.len() < 4 {
        return None;
    }
    let day: i64 = parts[0].parse().ok()?;
    let month = match parts[1].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[2].parse().ok()?;
    let mut ms = crate::util::days_from_civil(year, month, day) * 86_400_000;
    if let Some(clock) = parts.get(3) {
        let bits: Vec<&str> = clock.split(':').collect();
        if bits.len() >= 2 {
            let h: i64 = bits[0].parse().unwrap_or(0);
            let m: i64 = bits[1].parse().unwrap_or(0);
            let s: i64 = bits.get(2).and_then(|x| x.parse().ok()).unwrap_or(0);
            ms += ((h * 3600) + (m * 60) + s) * 1000;
        }
    }
    if let Some(tz) = parts.get(4) {
        let tz = tz.trim();
        if tz.len() == 5 {
            let sign = if tz.starts_with('-') { -1 } else { 1 };
            let th: i64 = tz[1..3].parse().unwrap_or(0);
            let tm: i64 = tz[3..5].parse().unwrap_or(0);
            ms -= sign * ((th * 3600) + (tm * 60)) * 1000;
        }
    }
    Some(ms)
}

/// 解析 feed 文本：RSS 2.0 用 <item>，Atom 用 <entry>。
pub fn parse_items(xml: &str, fallback_time: i64) -> Vec<FeedItem> {
    let lower = xml.to_ascii_lowercase();
    let (open, close) = if lower.contains("<item") {
        ("<item", "</item>")
    } else {
        ("<entry", "</entry>")
    };
    let mut blocks: Vec<&str> = Vec::new();
    let mut from = 0usize;
    while blocks.len() < MAX_ITEMS_PER_FETCH {
        let start = match lower[from..].find(open) {
            Some(i) => from + i,
            None => break,
        };
        let end = match lower[start..].find(close) {
            Some(i) => start + i + close.len(),
            None => break,
        };
        blocks.push(&xml[start..end]);
        from = end;
    }
    let mut out = Vec::new();
    for block in blocks {
        let title = strip_html(&pick_field(block, &["title"]));
        let link = pick_link(block);
        if title.is_empty() && link.is_empty() {
            continue;
        }
        let raw_guid = pick_field(block, &["guid", "id", "dc:identifier"]);
        let key = if !raw_guid.is_empty() {
            raw_guid.clone()
        } else if !link.is_empty() {
            link.clone()
        } else {
            format!("{}|{}", title, pick_field(block, &["pubDate", "published", "updated"]))
        };
        let encoded = pick_field(block, &["content:encoded"]);
        let full = if encoded.is_empty() { pick_field(block, &["content"]) } else { encoded };
        let description = pick_field(block, &["description", "summary"]);
        let raw_full = if full.is_empty() { description.clone() } else { full };
        // 不少源把正文 HTML 以实体形式塞在 description 里（&lt;p&gt;…），
        // 不先解一层实体，usable_html 看不到真实标签，阅读器就会退回纯文本、把标签当文字显示。
        let raw_full = decode_xml(&raw_full);
        let html = usable_html(&raw_full);
        let body = plain_to_paragraphs(&strip_html(&raw_full));
        let author = strip_html(&pick_field(block, &["dc:creator", "name", "author"]))
            .split('\n')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let summary_text = {
            let s = strip_html(&decode_xml(&description));
            if s.is_empty() { body.clone() } else { s }
        };
        let summary: String = summary_text.chars().take(240).collect();
        out.push(FeedItem {
            key,
            title: if title.is_empty() { link.clone() } else { title },
            link: if link.is_empty() { None } else { Some(link) },
            author: if author.is_empty() { None } else { Some(author) },
            summary: if summary.is_empty() { None } else { Some(summary) },
            content: if body.is_empty() { None } else { Some(body) },
            html,
            published_at: pick_time(block, fallback_time),
        });
    }
    out
}

/// 抓订阅源 XML：带 If-None-Match / If-Modified-Since，命中 304 视为未更新。
pub struct FetchOutcome {
    pub not_modified: bool,
    pub etag: Option<String>,
    pub xml: String,
}

pub fn fetch_feed(url: &str, etag: Option<&str>, last_fetch_at: Option<i64>) -> Result<FetchOutcome, crate::db::ApiError> {
    let mut headers: Vec<(&str, String)> = vec![
        ("User-Agent", FETCH_USER_AGENT.to_string()),
        (
            "Accept",
            "application/rss+xml, application/atom+xml, application/xml;q=0.9, */*;q=0.8".to_string(),
        ),
    ];
    if let Some(tag) = etag {
        if !tag.is_empty() {
            headers.push(("If-None-Match", tag.to_string()));
        }
    }
    if let Some(at) = last_fetch_at {
        if at > 0 {
            headers.push(("If-Modified-Since", crate::util::http_date(at)));
        }
    }
    let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let resp = net::get(url, &refs, 12_000)?;
    let etag_out = resp.etag.clone().or_else(|| etag.map(|e| e.to_string()));
    if resp.status == 304 {
        return Ok(FetchOutcome { not_modified: true, etag: etag_out, xml: String::new() });
    }
    if !(200..300).contains(&resp.status) {
        return Err(crate::db::ApiError::new(
            &format!("HTTP_{}", resp.status),
            &format!("订阅源返回 HTTP {}", resp.status),
        ));
    }
    Ok(FetchOutcome { not_modified: false, etag: etag_out, xml: resp.body })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 正文 HTML 以实体形式塞在 description 里时，要还原成真正的标签：
    /// 既要有 content_html 走 iframe 渲染，也不能让纯文本里残留 <p> 字样。
    #[test]
    fn escaped_html_in_description_is_decoded() {
        let xml = r#"<?xml version="1.0"?><rss><channel><item>
            <title>标题</title><link>https://example.com/a</link>
            <description>&lt;p&gt;第一段&lt;/p&gt;&lt;p&gt;第二段&lt;/p&gt;</description>
        </item></channel></rss>"#;
        let items = parse_items(xml, 0);
        assert_eq!(items.len(), 1);
        assert!(items[0].html.contains("<p>第一段</p>"), "html = {:?}", items[0].html);
        let body = items[0].content.clone().unwrap_or_default();
        assert!(body.contains("第一段") && body.contains("第二段"));
        assert!(!body.contains("<p>"), "body 里不该出现标签：{:?}", body);
    }

    #[test]
    fn cdata_html_is_kept_as_is() {
        let xml = r#"<rss><channel><item><title>T</title><link>https://e.com/b</link>
            <description><![CDATA[<div>原文</div>]]></description></item></channel></rss>"#;
        let items = parse_items(xml, 0);
        assert!(items[0].html.contains("<div>原文</div>"), "html = {:?}", items[0].html);
    }
}
