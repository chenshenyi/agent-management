//! 產生假資料。repo 是真的 git repo（假的 `.git` 會讓 `git worktree list` 失敗，量到的就不準）。

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use crate::sandbox::Sandbox;

/// 一層資料夾放幾個
const FAN_OUT: usize = 20;

#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub repositories: usize,
    /// 沒有任何 repo 的資料夾（掃描要走過、但不顯示）
    pub empty_folders: usize,
    pub worktrees: usize,
    pub sessions: usize,
    /// 另外做一個大 repo 的檔案數（0 是不做），量右側欄用
    pub big_files: usize,
    pub big_changed: usize,
}

fn failed(what: &str, path: &Path) -> impl FnOnce(io::Error) -> String {
    let message = format!("{what} {}", path.display());
    move |error| format!("{message} 失敗：{error}")
}

fn git(directory: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["-c", "commit.gpgsign=false", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid"])
        .args(args)
        .status()
        .map_err(failed("執行 git 於", directory))?;
    if status.success() { Ok(()) } else { Err(format!("git {} 失敗", args.join(" "))) }
}

fn copy_directory(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(failed("建立", to))?;
    for entry in fs::read_dir(from).map_err(failed("讀取", from))? {
        let entry = entry.map_err(failed("讀取", from))?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(failed("讀取", from))?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).map_err(failed("複製到", &target))?;
        }
    }
    Ok(())
}

/// 第 `index` 個 repo 的位置：每層最多 [`FAN_OUT`] 個
fn repository_path(tree: &Path, index: usize) -> PathBuf {
    let group = index.checked_div(FAN_OUT).unwrap_or_default();
    let area = group.checked_div(FAN_OUT).unwrap_or_default();
    tree.join(format!("area-{area:03}")).join(format!("group-{group:04}")).join(format!("repo-{index:05}"))
}

fn session_id(index: usize) -> String {
    format!("{index:08x}-0000-4000-8000-{index:012x}")
}

fn write(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(failed("建立", parent))?;
    }
    fs::write(path, content).map_err(failed("寫入", path))
}

/// 一個檔案很多的 repo：每個資料夾 100 個檔案，commit 後改掉一部分
fn big_repository(path: &Path, files: usize, changed: usize) -> Result<(), String> {
    fs::create_dir_all(path).map_err(failed("建立", path))?;
    git(path, &["init", "-q", "-b", "main"])?;
    let file = |index: usize| {
        let folder = index.checked_div(100).unwrap_or_default();
        path.join(format!("dir-{folder:04}")).join(format!("file-{index:06}.txt"))
    };
    for index in 0..files {
        write(&file(index), &"一行假內容 needle\n".repeat(20))?;
    }
    git(path, &["add", "-A"])?;
    git(path, &["commit", "-q", "-m", "big"])?;
    for index in 0..changed.min(files) {
        write(&file(index), "改過了\n")?;
    }
    Ok(())
}

/// 重新產生整份假資料
pub fn generate(sandbox: &Sandbox, shape: Shape) -> Result<(), String> {
    match fs::remove_dir_all(&sandbox.root) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed("清掉", &sandbox.root)(error)),
        _ => {}
    }
    fs::create_dir_all(sandbox.tree()).map_err(failed("建立", &sandbox.tree()))?;
    let tree = fs::canonicalize(sandbox.tree()).map_err(failed("開啟", &sandbox.tree()))?;

    let template = sandbox.root.join("template");
    fs::create_dir_all(&template).map_err(failed("建立", &template))?;
    git(&template, &["init", "-q", "-b", "main"])?;
    git(&template, &["commit", "-q", "--allow-empty", "-m", "init"])?;
    let repositories: Vec<PathBuf> = (0..shape.repositories).map(|index| repository_path(&tree, index)).collect();
    for repository in &repositories {
        copy_directory(&template.join(".git"), &repository.join(".git"))?;
    }
    for index in 0..shape.empty_folders {
        let folder = tree.join("empty").join(format!("{:03}", index.checked_rem(100).unwrap_or_default()));
        let folder = folder.join(format!("folder-{index:06}"));
        fs::create_dir_all(&folder).map_err(failed("建立", &folder))?;
    }

    // worktree 輪流分給各 repo；每五個有四個掛在前一個底下，做出跨 repo 的長鏈
    let worktree_root = sandbox.data().join("worktrees");
    if shape.big_files > 0 {
        big_repository(&tree.join("big"), shape.big_files, shape.big_changed)?;
    }
    let mut worktrees = Vec::new();
    let mut parents = BTreeMap::new();
    for (index, repository) in (0..shape.worktrees).zip(repositories.iter().cycle()) {
        let path = worktree_root.join(format!("wt-{index:05}"));
        let text = path.to_str().ok_or("路徑不是 UTF-8")?;
        git(repository, &["worktree", "add", "-q", "-b", &format!("wt-{index:05}"), text])?;
        let path = fs::canonicalize(&path).map_err(failed("開啟", &path))?;
        if index.checked_rem(5).unwrap_or_default() != 0
            && let Some(previous) = worktrees.last()
        {
            parents.insert(path.clone(), PathBuf::clone(previous));
        }
        worktrees.push(path);
    }
    let workspace = json!({ "version": 1, "roots": [tree], "worktree_directories": {}, "parents": parents });
    write(&sandbox.data().join("workspace.json"), &workspace.to_string())?;

    let directories: Vec<&PathBuf> = worktrees.iter().chain(&repositories).collect();
    for (index, directory) in (0..shape.sessions).zip(directories.iter().cycle()) {
        let id = session_id(index);
        let folder = sandbox.data().join("sessions").join(&id);
        let session = json!({
            "version": 2, "id": id, "title": format!("假任務 {index}"), "directory": directory,
            "created_at": format!("2026-01-01T00:00:{:02}Z", index.checked_rem(60).unwrap_or_default()),
        });
        write(&folder.join("session.json"), &session.to_string())?;
        let report = json!({
            "version": 2, "received_at": "2026-01-01T00:00:00Z", "problem": null, "raw": null,
            "report": { "status": "done", "summary": "假回報。".repeat(20), "changes": ["a", "b"],
                        "verification": "", "questions": [], "next_steps": [] },
        });
        write(&folder.join("result.json"), &report.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{repository_path, session_id};

    #[test]
    fn paths_and_ids_do_not_collide() {
        let paths: BTreeSet<_> = (0..1000).map(|index| repository_path(Path::new("/t"), index)).collect();
        let ids: BTreeSet<_> = (0..1000).map(session_id).collect();
        assert_eq!((paths.len(), ids.len()), (1000, 1000));
    }
}
