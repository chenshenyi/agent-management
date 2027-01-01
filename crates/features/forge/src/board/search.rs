//! 照狀態與文字找 MR：總覽只有開啟中的與最近合併進目前分支的，其他的到這裡問。

use std::path::Path;

use serde_json::Value;

use super::{Entry, github, gitlab, served, signed_in, text};
use crate::api::{Site, encoded};
use crate::{Forge, MrState};
use am_core::locale::tr;

/// 最多列幾個，最近有動靜的在前
pub const FOUND: usize = 50;

/// 找 `state` 的 MR；`wanted` 空的是全部，寫法照網站的搜尋（GitHub 收 `author:lin` 之類的條件）。草稿算開啟中
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入或連不上。
pub fn search(directory: &Path, forge: Forge, state: MrState, wanted: &str) -> Result<Vec<Entry>, String> {
    served(directory, forge)?;
    let found = match forge {
        Forge::GitHub => on_github(directory, state, wanted),
        Forge::GitLab => on_gitlab(directory, state, wanted),
    };
    found.map_err(|problem| signed_in(&problem, forge))
}

fn on_github(directory: &Path, state: MrState, wanted: &str) -> Result<Vec<Entry>, String> {
    // 合併過的在 GitHub 也算已關閉
    let only = if state == MrState::Closed { "is:unmerged" } else { "" };
    let terms: Vec<&str> =
        [wanted.trim(), only, "sort:updated-desc"].into_iter().filter(|one| !one.is_empty()).collect();
    let (state, limit) = (format!("--state={}", named(state)), format!("--limit={FOUND}"));
    let asked = format!("--search={}", terms.join(" "));
    let fields = "--json=number,title,state,isDraft,url,author,updatedAt";
    let answer = github::query(directory, &["pr", "list", &state, &limit, &asked, fields])?;
    let all: Vec<Value> = serde_json::from_str(&answer).map_err(|error| error.to_string())?;
    Ok(all.iter().map(|one| Entry { updated: text(one, "updatedAt"), ..github::found(one) }).collect())
}

fn on_gitlab(directory: &Path, state: MrState, wanted: &str) -> Result<Vec<Entry>, String> {
    let state = if state.is_open() { "opened" } else { named(state) };
    let asked = match wanted.trim() {
        "" => String::new(),
        wanted => format!("&search={}", encoded(wanted)),
    };
    let endpoint = format!("merge_requests?state={state}&order_by=updated_at&per_page={FOUND}{asked}");
    let answer = Site::here(directory, Forge::GitLab).get(&endpoint)?;
    let all = answer.as_array().ok_or_else(|| tr("Could not understand the answer of glab"))?;
    Ok(all.iter().map(|one| Entry { updated: text(one, "updated_at"), ..gitlab::found(one) }).collect())
}

const fn named(state: MrState) -> &'static str {
    match state {
        MrState::Open | MrState::Draft => "open",
        MrState::Merged => "merged",
        MrState::Closed => "closed",
    }
}
