//! 內建的右側欄分頁 plugin：用 [`am_plugin::Plugin`] 介面交出列、欄位與按鈕，畫面由通用的分頁畫。

pub mod approval;
pub mod bookmarks;
pub mod changes;
pub mod devices;
pub mod files;
pub mod forge;
pub mod git;
pub mod heavy;
mod history;
pub mod memory;
mod places;
mod progress;
pub mod quick;
mod review;
pub mod search;
mod stored;
pub mod todo;
mod tree;

use std::path::PathBuf;

use am_core::locale::tr;
use am_explorer::git::changes::Status;
use am_forge::board::feedback::Comment;
use am_plugin::{Query, TabRow};

/// 留言預覽最多幾個字
const PREVIEW: usize = 400;

/// 分頁正在看的資料夾
fn directory(query: &Query) -> Result<PathBuf, String> {
    query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())
}

/// 檔案狀態對到的語意色（Git 分頁與文件分頁共用）
pub(super) const fn status_tone(status: Status) -> &'static str {
    match status {
        Status::Added => "git-added",
        Status::Untracked => "git-untracked",
        Status::Renamed => "git-renamed",
        Status::Modified => "git-modified",
        Status::Deleted => "git-deleted",
        Status::Conflict => "git-conflict",
        Status::Ignored => "muted",
    }
}

/// 別人的一則留言，畫成一張卡片（改動、GitHub 與 GitLab 分頁共用）
fn said(one: &Comment) -> TabRow {
    let place = one.place();
    let cut = one.body.chars().count() > PREVIEW;
    let preview: String = one.body.chars().take(PREVIEW).collect();
    TabRow {
        id: one.url.clone(),
        card: true,
        label: if place.is_empty() { tr("Comment").to_owned() } else { place },
        detail: one.author.clone(),
        body: if cut { format!("{preview}…") } else { preview },
        more: tr("Open on the web").to_owned(),
        ..TabRow::default()
    }
}

#[cfg(test)]
mod files_test;
