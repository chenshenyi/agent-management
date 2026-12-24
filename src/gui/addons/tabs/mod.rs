//! 內建的右側欄分頁 plugin：用 [`am_plugin::Plugin`] 介面交出列、欄位與按鈕，畫面由通用的分頁畫。

pub mod approval;
pub mod bookmarks;
pub mod changes;
pub mod devices;
pub mod files;
pub mod forge;
pub mod git;
pub mod heavy;
pub mod memory;
mod places;
mod progress;
pub mod quick;
mod review;
pub mod search;
mod stored;
pub mod todo;

use am_explorer::git::changes::Status;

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
#[cfg(test)]
mod files_test;
