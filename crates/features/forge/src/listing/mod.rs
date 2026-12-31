//! 一個 repo 的 issue、里程碑與 pipeline：各自一份清單，各自的分頁與命令用。唯讀查詢。

mod issues;
mod milestones;
mod pipelines;

use std::path::Path;

use serde_json::Value;

use crate::Forge;
use crate::api::Site;
use crate::board::{Entry, served, signed_in};
use am_core::locale::tr;

/// 一次最多列幾筆
pub const LIMIT: usize = 30;

/// 列哪一種
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Issues,
    Milestones,
    Pipelines,
}

/// 開啟中的 issue 與里程碑，或最近的 pipeline；網站給的順序
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入、沒有 remote 或連不上。
pub fn fetch(directory: &Path, forge: Forge, kind: Kind) -> Result<Vec<Entry>, String> {
    served(directory, forge)?;
    let site = Site::here(directory, forge);
    let read = match kind {
        Kind::Issues => issues::fetch,
        Kind::Milestones => milestones::fetch,
        Kind::Pipelines => pipelines::fetch,
    };
    read(&site, forge).map_err(|problem| signed_in(&problem, forge))
}

/// 回應裡的那一串
fn array(value: &Value) -> Result<&[Value], String> {
    value.as_array().map(Vec::as_slice).ok_or_else(|| tr("Could not understand the response of the site").to_owned())
}
