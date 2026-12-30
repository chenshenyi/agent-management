//! 中間欄清單頁的內容：資料夾頁與待處理。兩頁的列都是 `ListItem`。

pub mod directory;
pub mod waiting;

use std::path::Path;

use crate::model::workspace::tree::Snapshot;

/// 列上寫的「在哪裡」：worktree 是 `repo · 資料夾名`，其他是資料夾名
pub fn label(snapshot: &Snapshot, path: &Path) -> String {
    let name = |one: &Path| one.file_name().unwrap_or(one.as_os_str()).to_string_lossy().into_owned();
    let owner = snapshot
        .worktrees
        .iter()
        .find(|(repository, all)| repository.as_path() != path && all.iter().any(|one| one.path == path));
    match owner {
        Some((repository, _)) => format!("{} · {}", name(repository), name(path)),
        None => name(path),
    }
}

#[cfg(test)]
mod tests;
