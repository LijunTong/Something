// 每日一言：uapis 的随机句子接口（古诗文 / 网络句子等语料）。
// 纯网络取数，不写库、不缓存：每次点一下就是一次独立请求，和主窗口的其它域解耦。
// 文档：https://uapis.cn/docs/api-reference/get-saying-random
use serde_json::{json, Value};

use crate::db::ApiError;

const URL: &str =
    "https://uapis.cn/api/v1/saying/random?mode=random&scene=morning&source=caoxingyu+sentence";

pub fn handle(method: &str) -> Result<Value, ApiError> {
    match method {
        "random" => random(),
        other => Err(ApiError::not_migrated(&format!("saying:{}", other))),
    }
}

fn random() -> Result<Value, ApiError> {
    let v = crate::net::get_json(URL, &[], 8000)?;
    let content = v
        .get("content")
        .and_then(|x| x.as_str())
        .map(|s| s.trim())
        .unwrap_or("");
    if content.is_empty() {
        return Err(ApiError::new("BAD_JSON", "每日一言接口没有返回内容"));
    }
    // 只回传界面要用的四个字段：原文、出处、作者、分类
    Ok(json!({
        "content": content,
        "source": v.get("source").and_then(|x| x.as_str()).unwrap_or(""),
        "author": v.get("author").and_then(|x| x.as_str()).unwrap_or(""),
        "category": v.get("category").and_then(|x| x.as_str()).unwrap_or(""),
    }))
}
