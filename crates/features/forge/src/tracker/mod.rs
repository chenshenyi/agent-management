//! issue、里程碑與 Releases 分頁要的：清單、一個 issue 的內文與留言、里程碑底下有什麼、release 的說明。唯讀查詢；改網站的走核可。

pub mod choices;
pub mod issue;
pub mod milestone;
pub mod release;

use std::path::Path;

use serde_json::Value;

use crate::Forge;
use crate::api::Site;
use crate::board::{served, signed_in, text};
use am_core::locale::tr;

/// 回應裡的那一串
pub(crate) fn array(value: &Value) -> Result<&[Value], String> {
    value.as_array().map(Vec::as_slice).ok_or_else(puzzled)
}

fn puzzled() -> String {
    tr("Could not understand the response of the site").to_owned()
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

/// `value[key]` 裡每一個的 `name`
fn names(value: &Value, key: &str, name: &str) -> Vec<String> {
    let all = value.get(key).and_then(Value::as_array).into_iter().flatten();
    // GitLab 的標籤直接是字串
    all.map(|one| one.as_str().map_or_else(|| text(one, name), str::to_owned)).collect()
}

/// 問之前確認 repo 在這一家；問不到時提醒工具要裝好、登入好
fn ask<T>(directory: &Path, forge: Forge, read: impl FnOnce(&Site<'_>) -> Result<T, String>) -> Result<T, String> {
    served(directory, forge)?;
    read(&Site::here(directory, forge)).map_err(|problem| signed_in(&problem, forge))
}
