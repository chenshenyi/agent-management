//! 新 worktree 的準備步驟：從主要的 checkout 複製檔案、共用資料夾、跑使用者設定的指令。
//! 設定寫在資料夾的設定檔時，跟其他設定一樣要信任過才算數（`config::resolved`）。

use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use super::main_checkout;
use crate::actions::quick::background::{self, Run};
use crate::actions::{Context, config};
use crate::model::quick::Limits;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 指令的記錄存在哪一個代號底下；跟快速指令的 UUID 不會撞在一起
fn key(path: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    format!("setup-{:016x}", hasher.finish())
}

/// 設定裡寫的路徑只能指到 repo 裡面，也不能碰 `.git`
fn relative(text: &str) -> Option<PathBuf> {
    let path = Path::new(text.trim().trim_end_matches('/'));
    let inside = path.components().all(|one| matches!(one, Component::Normal(name) if name != ".git"));
    (inside && path.components().next().is_some()).then(|| path.to_path_buf())
}

/// 不跟著符號連結走：連結照原樣複製
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_symlink() {
        return symlink(fs::read_link(from)?, to);
    }
    if !kind.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// 一個 worktree 與它的主要 checkout
struct Pair<'path> {
    repository: &'path Path,
    worktree: &'path Path,
}

impl Pair<'_> {
    /// 檢查過的來源與目的地；不必做或不能做時說明原因（`Err`）
    fn ends(&self, text: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
        let name =
            relative(text).ok_or_else(|| trf!("“{text}” was skipped: it has to be a path inside the repo", text))?;
        let failed = |error: io::Error| trf!("“{text}” was skipped: {error}", text, error);
        let from = self.repository.join(&name);
        if fs::symlink_metadata(&from).is_err() {
            return Err(trf!("“{text}” was skipped: the repo does not have it", text));
        }
        // 中途的符號連結可能指到 repo 外面
        if !fs::canonicalize(&from).map_err(failed)?.starts_with(self.repository) {
            return Err(trf!("“{text}” was skipped: it has to be a path inside the repo", text));
        }
        let to = self.worktree.join(&name);
        if fs::symlink_metadata(&to).is_ok() {
            return Err(trf!("“{text}” was skipped: the worktree already has it", text));
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
            if !fs::canonicalize(parent).map_err(failed)?.starts_with(self.worktree) {
                return Err(trf!("“{text}” was skipped: it has to be a path inside the repo", text));
            }
        }
        Ok((from, to, name))
    }

    fn copy(&self, text: &str) -> Result<(), String> {
        let (from, to, _) = self.ends(text)?;
        copy(&from, &to).map_err(|error| trf!("Could not copy “{text}”: {error}", text, error))
    }

    fn share(&self, text: &str) -> Result<(), String> {
        let (from, to, name) = self.ends(text)?;
        symlink(&from, &to).map_err(|error| trf!("Could not share “{text}”: {error}", text, error))?;
        // `node_modules/` 這種只比對資料夾的規則不認符號連結，不補一條的話 worktree 一直有未追蹤的檔案
        if am_git::ignored(self.repository, &name) && !am_git::ignored(self.worktree, &name) {
            let excluded = am_git::exclude_file(self.repository, &name.to_string_lossy());
            return excluded.map_err(|problem| problem.to_string());
        }
        Ok(())
    }
}

/// 照設定準備一個 worktree；指令在背景跑，不等它。回傳沒做到的事
pub fn run(context: &Context, worktree: &Path) -> Outcome<Vec<String>> {
    let worktree = &fs::canonicalize(worktree).map_err(|error| Problem::io(tr("open"), worktree, &error))?;
    let repository = &main_checkout(worktree)?;
    if repository == worktree {
        return Err(Problem::Refused(tr("This is the repo itself, not a worktree").to_owned()));
    }
    let found = config::resolved(context, Some(repository))?;
    let setup = found.config.worktree;
    let mut notes = found.problems;
    let pair = Pair { repository, worktree };
    let copied = setup.copy.iter().map(|one| pair.copy(one));
    let shared = setup.share.iter().map(|one| pair.share(one));
    notes.extend(copied.chain(shared).filter_map(Result::err));
    let command = setup.command.trim();
    if !command.is_empty() {
        let name = trf!("Setup of {name}", name = worktree.file_name().unwrap_or_default().to_string_lossy());
        background::start(context, &key(worktree), &name, worktree, command, &Limits::default())?;
    }
    Ok(notes)
}

/// 最近一次跑指令的狀態；沒跑過是 `None`
pub fn latest(context: &Context, worktree: &Path) -> Option<Run> {
    background::latest(context, &key(worktree), None)
}

pub fn stop(context: &Context, worktree: &Path) -> Outcome {
    background::stop(context, &key(worktree))
}

/// 移除 worktree 之後連記錄一起刪
pub(super) fn forget(context: &Context, worktree: &Path) -> Outcome {
    background::forget(context, &key(worktree))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::process::Command;

    use super::{Pair, relative};

    fn git(directory: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.arg("-C").arg(directory).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(arguments);
        assert!(command.status().unwrap().success(), "{arguments:?}");
    }

    #[test]
    fn only_paths_inside_the_repository_are_accepted() {
        for good in [".env", "node_modules/", "apps/web/.env"] {
            assert!(relative(good).is_some(), "{good}");
        }
        for bad in ["", "/etc/passwd", "../other", "a/../../b", ".git", ".git/config", "."] {
            assert!(relative(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn files_are_copied_folders_shared_and_git_stays_clean() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let (repository, worktree) = (top.join("api"), top.join("feature"));
        fs::create_dir_all(repository.join("node_modules/left")).unwrap();
        fs::create_dir_all(top.join("outside")).unwrap();
        fs::write(repository.join(".gitignore"), "node_modules/\n.env\n").unwrap();
        fs::write(repository.join(".env"), "KEY=1").unwrap();
        fs::write(repository.join("README"), "hi").unwrap();
        git(&repository, &["init", "-q", "-b", "main"]);
        git(&repository, &["add", ".gitignore", "README"]);
        git(&repository, &["commit", "-qm", "first"]);
        git(&repository, &["worktree", "add", "-q", "-b", "feature", worktree.to_str().unwrap()]);
        symlink(top.join("outside"), repository.join("away")).unwrap();

        let pair = Pair { repository: &repository, worktree: &worktree };
        assert_eq!(pair.copy(".env"), Ok(()));
        assert_eq!(pair.share("node_modules/"), Ok(()));
        assert_eq!(fs::read_to_string(worktree.join(".env")).unwrap(), "KEY=1");
        assert!(worktree.join("node_modules/left").is_dir());
        // 已經有的不覆蓋、沒有的與指到外面的不做
        for skipped in ["README", "missing", "away"] {
            assert!(pair.copy(skipped).is_err(), "{skipped}");
        }
        let left = am_git::leftovers(&worktree).unwrap();
        assert_eq!(left.changes, Vec::<String>::new());
        // 移除 worktree 不能刪到共用的內容
        am_git::remove_worktree(&repository, &worktree, false).unwrap();
        assert!(!worktree.exists() && repository.join("node_modules/left").is_dir());
    }
}
