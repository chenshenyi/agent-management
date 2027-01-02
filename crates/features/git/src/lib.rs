//! 呼叫 git 管理 worktree。

pub mod branches;
pub mod changes;
pub mod history;
pub mod ignored;
pub mod jj;
pub mod remote;
pub mod request;
pub mod restore;
pub mod rewrite;
pub mod snapshot;
pub mod stash;
pub mod sync;
pub mod tags;
pub mod trace;

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// `git worktree list` 的一筆
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// detached HEAD 時是空的
    pub branch: String,
}

fn git(directory: &Path, args: &[&str]) -> Outcome<String> {
    let output = paths::command("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .map_err(|error| Problem::io(tr("run git in"), directory, &error))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(Problem::Fatal(trf!(
            "git {args} failed: {message}",
            args = args.join(" "),
            message = message.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
}

fn text(path: &Path) -> Outcome<&str> {
    path.to_str().ok_or_else(|| Problem::Fatal(trf!("The path is not UTF-8: {path}", path = path.display())))
}

fn parse_worktrees(porcelain: &str) -> Vec<Worktree> {
    let mut worktrees: Vec<Worktree> = Vec::new();
    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            worktrees.push(Worktree { path: PathBuf::from(path), branch: String::new() });
        } else if let Some(branch) = line.strip_prefix("branch refs/heads/")
            && let Some(last) = worktrees.last_mut()
        {
            branch.clone_into(&mut last.branch);
        }
    }
    worktrees
}

/// `directory` 所在 checkout 的根目錄；不在 repo 裡時是 `None`
pub fn toplevel(directory: &Path) -> Option<PathBuf> {
    git(directory, &["rev-parse", "--show-toplevel"]).ok().map(PathBuf::from)
}

/// 這個 repo 放 refs 的資料夾：它的 worktree 都是同一個
#[must_use]
pub fn shared_folder(directory: &Path) -> Option<PathBuf> {
    git(directory, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok().map(PathBuf::from)
}

/// 本機分支，依名稱排序
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn branches(repository: &Path) -> Outcome<Vec<String>> {
    let names = git(repository, &["for-each-ref", "--format=%(refname:short)", "refs/heads"])?;
    Ok(names.lines().map(str::to_owned).collect())
}

/// 抓下來過的 `remote` 上的分支，名稱不含 `remote/`，依名稱排序
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn remote_branches(repository: &Path, remote: &str) -> Outcome<Vec<String>> {
    let names = git(repository, &["for-each-ref", "--format=%(refname:lstrip=3)", &format!("refs/remotes/{remote}")])?;
    Ok(names.lines().filter(|name| *name != "HEAD").map(str::to_owned).collect())
}

/// 分支跟它的上游差幾個 commit
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Track {
    pub ahead: u32,
    pub behind: u32,
}

impl Track {
    /// 例：`↑2 ↓1`；一樣新是空的
    #[must_use]
    pub fn label(self) -> String {
        [('↑', self.ahead), ('↓', self.behind)]
            .iter()
            .filter(|(_, count)| *count > 0)
            .map(|(arrow, count)| format!("{arrow}{count}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// 有上游的本機分支 → 差距
pub type Branches = BTreeMap<String, Track>;

/// `分支<tab>上游<tab>ahead 2, behind 1`；沒有上游或上游已經刪掉的不列
fn parse_tracking(output: &str) -> Branches {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let (branch, upstream, difference) = (fields.next()?, fields.next()?, fields.next().unwrap_or_default());
            if upstream.is_empty() || difference == "gone" {
                return None;
            }
            let mut track = Track::default();
            for part in difference.split(", ") {
                match part.split_once(' ') {
                    Some(("ahead", count)) => track.ahead = count.parse().ok()?,
                    Some(("behind", count)) => track.behind = count.parse().ok()?,
                    _ => {}
                }
            }
            Some((branch.to_owned(), track))
        })
        .collect()
}

/// 跟本機記得的上游比（不連網）
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn tracking(repository: &Path) -> Outcome<Branches> {
    let format = "--format=%(refname:short)%09%(upstream)%09%(upstream:track,nobracket)";
    Ok(parse_tracking(&git(repository, &["for-each-ref", format, "refs/heads"])?))
}

/// repo 的全部 worktree，第一筆是主要的 checkout；資料夾已經不在的不列
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn worktrees(directory: &Path) -> Outcome<Vec<Worktree>> {
    let mut all = parse_worktrees(&git(directory, &["worktree", "list", "--porcelain"])?);
    all.retain(|worktree| worktree.path.is_dir());
    Ok(all)
}

/// worktree 裡還沒進版本控制的東西
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Leftovers {
    /// 未 commit 的改動與未追蹤的檔案；有這些時 git 不讓移除
    pub changes: Vec<String>,
    /// 被忽略的檔案；移除時一起刪掉，不會提醒
    pub ignored: Vec<String>,
}

fn parse_leftovers(porcelain: &str) -> Leftovers {
    let mut leftovers = Leftovers::default();
    for line in porcelain.lines() {
        match line.split_at_checked(3) {
            Some(("!! ", path)) => leftovers.ignored.push(path.to_owned()),
            Some((_, path)) => leftovers.changes.push(path.to_owned()),
            None => {}
        }
    }
    leftovers
}

/// # Errors
///
/// git 執行不了或回報失敗。
pub fn leftovers(worktree: &Path) -> Outcome<Leftovers> {
    // 讀狀態時不順手改 index，才不會跟 agent 的 git 指令搶 `index.lock`
    let args = ["--no-optional-locks", "-c", "core.quotepath=false", "status", "--porcelain", "--ignored"];
    let status = git(worktree, &args)?;
    Ok(parse_leftovers(&status))
}

/// `name` 指的 commit 的完整 hash；沒有這個 commit 是 `None`
#[must_use]
pub fn commit_of(repository: &Path, name: &str) -> Option<String> {
    git(repository, &["rev-parse", "--verify", "--quiet", "--end-of-options", &format!("{name}^{{commit}}")]).ok()
}

/// `path`（相對 repo 根目錄）在某個 commit 裡的內容；那時沒有這個檔案、或不是文字，是 `None`
#[must_use]
pub fn file_at(repository: &Path, commit: &str, path: &str) -> Option<String> {
    let mut command = paths::command("git");
    command.arg("-C").arg(repository).args(["cat-file", "blob"]).arg(format!("{commit}:{path}"));
    let output = command.output().ok()?;
    output.status.success().then(|| String::from_utf8(output.stdout).ok())?
}

/// 是不是合法的分支（或 tag）名稱；不會被當成旗標
#[must_use]
pub fn valid_name(repository: &Path, name: &str) -> bool {
    !name.starts_with('-') && git(repository, &["check-ref-format", &format!("refs/heads/{name}")]).is_ok()
}

#[must_use]
pub fn branch_exists(repository: &Path, branch: &str) -> bool {
    let reference = format!("refs/heads/{branch}");
    git(repository, &["show-ref", "--verify", "--quiet", &reference]).is_ok()
}

/// 可能是預設分支的名稱，最可能的在前；不保證存在
fn default_candidates(repository: &Path) -> impl Iterator<Item = String> {
    let remote = git(repository, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]).ok();
    let local = remote.as_deref().and_then(|name| name.strip_prefix("origin/")).map(str::to_owned);
    let guessed = ["origin/main", "origin/master", "main", "master"].map(str::to_owned);
    remote.into_iter().chain(local).chain(guessed)
}

/// `branch` 的內容是不是都已經在預設分支裡，回傳那個分支的名稱。
/// 比對「合併之後的內容跟預設分支一樣」，所以 squash 或 rebase 合併的也認得；合併之後同一處又改過的會漏掉
#[must_use]
pub fn merged_into(repository: &Path, branch: &str) -> Option<String> {
    let tip = commit_of(repository, &format!("refs/heads/{branch}"))?;
    let mut seen = Vec::new();
    default_candidates(repository).find(|target| {
        if target == branch || seen.contains(target) {
            return false;
        }
        seen.push(target.clone());
        let Some(base) = commit_of(repository, target) else {
            return false;
        };
        let merged = git(repository, &["merge-tree", "--write-tree", &base, &tip]);
        let tree = git(repository, &["rev-parse", "--verify", "--quiet", &format!("{base}^{{tree}}")]);
        matches!((merged, tree), (Ok(merged), Ok(tree)) if merged == tree)
    })
}

/// 開 worktree。分支已經存在就直接取出（不能同時指定 `base`），否則從 `base` 開新分支
///
/// # Errors
///
/// 分支已經存在卻指定了起點（`Refused`）、路徑不是 UTF-8，或 git 失敗。
pub fn add_worktree(repository: &Path, path: &Path, branch: &str, base: Option<&str>) -> Outcome {
    let exists = branch_exists(repository, branch);
    let path = text(path)?;
    match (exists, base) {
        (true, Some(_)) => {
            Err(Problem::Refused(trf!("Branch {branch} already exists, so it cannot be given a start point", branch)))
        }
        (true, None) => git(repository, &["worktree", "add", path, branch]).map(drop),
        (false, base) => git(repository, &["worktree", "add", "-b", branch, path, base.unwrap_or("HEAD")]).map(drop),
    }
}

/// 移除 worktree，分支保留。有未 commit 的改動時 git 會拒絕，除非 `force`
///
/// # Errors
///
/// 路徑不是 UTF-8、有未 commit 的改動而沒有 `force`，或 git 失敗。
pub fn remove_worktree(repository: &Path, path: &Path, force: bool) -> Outcome {
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(text(path)?);
    git(repository, &args).map(drop)
}

/// `path`（相對 `directory`）是不是被忽略。只比對資料夾的規則（`node_modules/`）對符號連結不算數
#[must_use]
pub fn ignored(directory: &Path, path: &Path) -> bool {
    text(path).is_ok_and(|path| git(directory, &["check-ignore", "--quiet", "--", path]).is_ok())
}

/// 把 repo 內的資料夾寫進 `info/exclude`（只在本機生效），worktree 才不會出現在 `git status`
///
/// # Errors
///
/// 路徑不是 UTF-8、git 失敗或寫不了 `info/exclude`。
pub fn exclude(repository: &Path, directory: &Path) -> Outcome {
    add_exclude(repository, &format!("/{}/", text(directory)?.trim_matches('/')))
}

/// 同上，排除 repo 根目錄的一個檔
///
/// # Errors
///
/// git 失敗或寫不了 `info/exclude`。
pub fn exclude_file(repository: &Path, name: &str) -> Outcome {
    add_exclude(repository, &format!("/{name}"))
}

fn add_exclude(repository: &Path, line: &str) -> Outcome {
    let common = git(repository, &["rev-parse", "--git-common-dir"])?;
    let file = repository.join(common).join("info").join("exclude");
    let mut content = match fs::read_to_string(&file) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Problem::io(tr("read"), &file, &error)),
    };
    if content.lines().any(|existing| existing == line) {
        return Ok(());
    }
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(line);
    content.push('\n');
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
    }
    fs::write(&file, content).map_err(|error| Problem::io(tr("write"), &file, &error))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Track, parse_leftovers, parse_tracking, parse_worktrees};

    #[test]
    fn separates_ignored_files_from_changes() {
        let leftovers = parse_leftovers(" M a.rs\n?? new file\n!! .env\n!! target/\n");
        assert_eq!(leftovers.changes, ["a.rs", "new file"]);
        assert_eq!(leftovers.ignored, [".env", "target/"]);
    }

    #[test]
    fn counts_only_branches_that_still_have_an_upstream() {
        // `trim_end` 之後沒有差距的最後一行會少掉結尾的 tab
        let found = parse_tracking("a\to/a\tahead 2, behind 1\nb\t\t\nc\to/c\tgone\nd\to/d\tbehind 3\ne\to/e");
        let labels: Vec<_> = found.iter().map(|(branch, track)| (branch.as_str(), track.label())).collect();
        assert_eq!(labels, [("a", "↑2 ↓1".to_owned()), ("d", "↓3".to_owned()), ("e", String::new())]);
        assert_eq!(found["e"], Track::default());
    }

    #[test]
    fn reads_paths_and_branches() {
        let porcelain = "worktree /a\nHEAD 1\nbranch refs/heads/main\n\nworktree /b c\nHEAD 2\ndetached\n";
        let parsed = parse_worktrees(porcelain);
        let pairs: Vec<_> = parsed.iter().map(|one| (one.path.clone(), one.branch.as_str())).collect();
        assert_eq!(pairs, [(PathBuf::from("/a"), "main"), (PathBuf::from("/b c"), "")]);
    }
}
