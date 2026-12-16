//! 呼叫 git 管理 worktree。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::paths;
use super::problem::{Outcome, Problem};

fn git(directory: &Path, args: &[&str]) -> Outcome<String> {
    let output = paths::command("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .map_err(|error| Problem::io("執行 git 於", directory, &error))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(Problem::Fatal(format!("git {} 失敗：{}", args.join(" "), message.trim())));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
}

fn text(path: &Path) -> Outcome<&str> {
    path.to_str().ok_or_else(|| Problem::Fatal(format!("路徑不是 UTF-8：{}", path.display())))
}

/// `directory` 所在 repo 的根目錄
pub fn root(directory: &Path) -> Outcome<PathBuf> {
    git(directory, &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

/// 從 `HEAD` 開一個新分支與它的 worktree
pub fn add_worktree(repository: &Path, path: &Path, branch: &str) -> Outcome {
    git(repository, &["worktree", "add", "-b", branch, text(path)?, "HEAD"]).map(drop)
}

/// 移除 worktree，分支保留。有未 commit 的改動時 git 會拒絕，除非 `force`
pub fn remove_worktree(repository: &Path, path: &Path, force: bool) -> Outcome {
    if !path.exists() {
        return git(repository, &["worktree", "prune"]).map(drop);
    }
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(text(path)?);
    git(repository, &args).map(drop)
}

/// 把 repo 內的資料夾寫進 `info/exclude`（只在本機生效），worktree 才不會出現在 `git status`
pub fn exclude(repository: &Path, directory: &Path) -> Outcome {
    let common = git(repository, &["rev-parse", "--git-common-dir"])?;
    let file = repository.join(common).join("info").join("exclude");
    let line = format!("/{}/", text(directory)?.trim_matches('/'));
    let mut content = match fs::read_to_string(&file) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Problem::io("讀取", &file, &error)),
    };
    if content.lines().any(|existing| existing == line) {
        return Ok(());
    }
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&line);
    content.push('\n');
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io("建立", parent, &error))?;
    }
    fs::write(&file, content).map_err(|error| Problem::io("寫入", &file, &error))
}
