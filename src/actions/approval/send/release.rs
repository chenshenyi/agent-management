//! 在 GitLab 發 release：`glab release create` 會把參數裡的檔名當附檔上傳，直接打 API 只送卡片上的字。
//! GitHub 的走 `gh release create`，見 [`super::steps`]。

use serde_json::{Value, json};

use super::failed;
use crate::model::approval::{Content, Item};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_forge::Forge;
use am_forge::api::Site;

/// 網站上還沒有那個標籤時，照 `ref` 建立；已經有的話不理會它
fn request(content: &Content) -> Value {
    let Content { title, body, target, commit, .. } = content;
    json!({ "tag_name": target, "name": title, "description": body, "ref": commit })
}

pub fn send(item: &Item) -> Outcome<String> {
    let site = Site::here(&item.directory, Forge::GitLab);
    let answer = site.send("POST", "releases", Some(&request(&item.content))).map_err(failed)?;
    let url = answer.pointer("/_links/self").and_then(Value::as_str).unwrap_or_default();
    Ok(format!("{}\n{url}", tr("Sent")))
}
