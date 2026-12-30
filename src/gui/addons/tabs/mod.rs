//! 內建的右側欄分頁 plugin：用 [`am_plugin::Plugin`] 介面交出列、欄位與按鈕，畫面由通用的分頁畫。

pub mod approval;
pub mod bookmarks;
pub mod changes;
pub mod cleanup;
pub mod devices;
pub mod files;
pub mod forge;
pub mod git;
pub mod heavy;
mod history;
pub mod memory;
pub(super) mod places;
mod progress;
pub mod quick;
mod review;
pub mod search;
mod stored;
pub mod todo;
mod tree;

use std::path::{Path, PathBuf};

use am_core::locale::tr;
use am_explorer::git::changes::Status;
use am_forge::board::feedback::Comment;
use am_plugin::thread::Thread;
use am_plugin::{Action, Query, TabRow};

/// 留言預覽最多幾個字
const PREVIEW: usize = 400;

/// 分頁正在看的資料夾
fn directory(query: &Query) -> Result<PathBuf, String> {
    query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())
}

/// 資料夾名稱；沒有名稱的（根目錄）是整個路徑
fn folder(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// 列尾的「⋯」：開這一列的右鍵選單（畫面認代號是空的 `more`）
fn opens_menu() -> Action {
    Action::new("", "").icon("more")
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

/// 留言那一列的代號開頭，後面是網址：點了在中間欄看整串
const THREAD: &str = "thread:";

/// 一串留言，畫成一張卡片（改動、GitHub 與 GitLab 分頁共用）
fn said(one: &Comment) -> TabRow {
    let place = one.place();
    let cut = one.body.chars().count() > PREVIEW;
    let preview: String = one.body.chars().take(PREVIEW).collect();
    TabRow {
        id: format!("{THREAD}{}", one.url),
        card: true,
        label: if place.is_empty() { tr("Comment").to_owned() } else { place },
        detail: one.author.clone(),
        body: if cut { format!("{preview}…") } else { preview },
        more: tr("Read the whole thread").to_owned(),
        menu: vec![Action::new("web", tr("Open on the web"))],
        ..TabRow::default()
    }
}

/// 點的是不是一串留言
fn thread(request: &str, comments: &[Comment], query: &Query) -> Option<Thread> {
    let url = query.item.as_deref().filter(|_| query.action.is_none())?.strip_prefix(THREAD)?;
    let comment = comments.iter().find(|one| one.url == url)?.clone();
    Some(Thread { request: request.to_owned(), comment })
}

#[cfg(test)]
mod files_test;
