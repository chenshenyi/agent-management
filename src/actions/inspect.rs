//! 右側欄的動作：檔案樹、git 狀態與 diff、暫存、commit、開檔案。命令列與視窗共用。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::Context;
use crate::model::inspect::changes::{self, Change, Status};
use crate::model::inspect::diff;
use crate::model::inspect::files::{self, Entry};
use crate::system::git::{self, changes as worktree};
use crate::system::paths;
use crate::system::problem::{Outcome, Problem};

/// 要看的資料夾與它所在的 repo
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// 不在 git repo 裡是 `None`
    pub top: Option<PathBuf>,
}

impl Target {
    pub fn open(directory: &Path) -> Outcome<Self> {
        let directory = fs::canonicalize(directory).map_err(|error| Problem::io("開啟", directory, &error))?;
        let top = git::toplevel(&directory);
        Ok(Self { directory, top })
    }

    fn repository(&self) -> Outcome<&Path> {
        self.top.as_deref().ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))
    }

    /// 資料夾相對 repo 根目錄的前綴（結尾帶 `/`，在根目錄時是空字串）
    fn prefix(&self) -> String {
        let relative = self.top.as_deref().and_then(|top| self.directory.strip_prefix(top).ok());
        let text = relative.map_or_default(|path| path.to_string_lossy().into_owned());
        if text.is_empty() { text } else { format!("{text}/") }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Overview {
    pub branch: String,
    pub changes: Vec<Change>,
}

pub fn status(target: &Target) -> Outcome<Overview> {
    let top = target.repository()?;
    Ok(Overview { branch: worktree::branch(top), changes: changes::parse(&worktree::status(top)?) })
}

/// 看什麼樣的檔案樹
#[derive(Debug, Clone, Default)]
pub struct View {
    pub expanded: BTreeSet<String>,
    pub changed_only: bool,
    pub filter: String,
}

/// 檔案樹；路徑相對 `target.directory`。布林值代表清單被上限截掉
pub fn files(target: &Target, view: &View) -> Outcome<(Vec<Entry>, bool)> {
    let prefix = target.prefix();
    let changed: Vec<(String, Status)> = match &target.top {
        Some(_) => status(target)?
            .changes
            .iter()
            .filter_map(|change| Some((change.path.strip_prefix(&prefix)?.to_owned(), change.overall())))
            .collect(),
        None => Vec::new(),
    };
    let statuses = files::statuses(changed.iter().map(|(path, status)| (path.as_str(), *status)));
    let filter = view.filter.trim().to_lowercase();
    if view.changed_only {
        let paths = changed.iter().map(|(path, _)| path.as_str()).filter(|path| path.to_lowercase().contains(&filter));
        return Ok((files::from_paths(paths, &statuses), false));
    }
    if !filter.is_empty() {
        let (found, truncated) = files::find(&target.directory, &filter);
        return Ok((files::from_paths(found.iter().map(String::as_str), &statuses), truncated));
    }
    let ignored = |relative: &[String]| {
        let Some(top) = &target.top else {
            return Vec::new();
        };
        let full: Vec<String> = relative.iter().map(|path| format!("{prefix}{path}")).collect();
        let found = worktree::ignored(top, &full);
        found.iter().filter_map(|path| path.strip_prefix(&prefix)).map(str::to_owned).collect()
    };
    Ok((files::tree(&target.directory, &view.expanded, &statuses, &ignored), false))
}

/// `path` 相對 repo 根目錄。改名的檔案要連原路徑一起給，git 才認得出改名
fn with_original(changes: &[Change], path: &str) -> Vec<String> {
    let original = changes.iter().find(|change| change.path == path).and_then(|change| change.original.clone());
    original.into_iter().chain([path.to_owned()]).collect()
}

pub fn diff(target: &Target, path: &str, staged: bool) -> Outcome<Vec<diff::Line>> {
    let top = target.repository()?;
    let found = status(target)?.changes;
    let untracked = found.iter().any(|change| change.path == path && change.unstaged == Some(Status::Untracked));
    let text = if untracked && !staged {
        worktree::diff_untracked(top, path)?
    } else {
        worktree::diff(top, &with_original(&found, path), staged)?
    };
    Ok(diff::parse(&text))
}

/// `paths` 相對 repo 根目錄；空的代表全部
pub fn stage(target: &Target, paths: &[String]) -> Outcome {
    let top = target.repository()?;
    let paths = if paths.is_empty() { vec![".".to_owned()] } else { paths.to_vec() };
    worktree::stage(top, &paths)
}

pub fn unstage(target: &Target, paths: &[String]) -> Outcome {
    let top = target.repository()?;
    let found = status(target)?.changes;
    let paths = if paths.is_empty() {
        vec![".".to_owned()]
    } else {
        paths.iter().flat_map(|path| with_original(&found, path)).collect()
    };
    worktree::unstage(top, &paths)
}

pub fn commit(target: &Target, message: &str) -> Outcome<String> {
    let top = target.repository()?;
    if message.trim().is_empty() {
        return Err(Problem::Refused("commit 訊息不可以是空的".to_owned()));
    }
    if !status(target)?.changes.iter().any(|change| change.staged.is_some()) {
        return Err(Problem::Refused("沒有已暫存的改動".to_owned()));
    }
    worktree::commit(top, message)
}

/// 用設定的 App 開檔案：依副檔名，沒設定的照系統預設
pub fn open_file(context: &Context, file: &Path) -> Outcome {
    let extension = file.extension().map_or_default(|one| one.to_string_lossy().to_lowercase());
    let mut command = paths::command("open");
    if let Some(app) = context.config.open.files.get(&extension) {
        command.args(["-a", app]);
    }
    let status = command.arg(file).status().map_err(|error| Problem::io("開啟", file, &error))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(format!("開不了 {}", file.display()))) }
}
