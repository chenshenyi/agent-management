//! 本機分支：列出、切換、新增、改名、合併進目前分支、刪除。照使用者的 git 設定跑（簽章、hooks）。

pub mod compare;
pub mod restack;

use std::path::{Path, PathBuf};

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::changes::{checked, run};
use crate::{Track, git, parse_tracking, valid_name};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// 最新的 commit
    pub tip: String,
    /// 取出它的 checkout；沒有是 `None`
    pub worktree: Option<PathBuf>,
    /// 跟本機記得的上游的差距；沒有上游是 `None`
    pub track: Option<Track>,
    /// 最後一個 commit 的時間（Unix 秒）
    pub at: i64,
}

impl Branch {
    /// 正在別的 worktree 裡用
    #[must_use]
    pub fn elsewhere(&self, top: &Path) -> bool {
        self.worktree.as_deref().is_some_and(|one| one != top)
    }
}

/// 本機分支，最近動過的在前
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn list(top: &Path) -> Outcome<Vec<Branch>> {
    let format = "--format=%(objectname)\u{1f}%(worktreepath)\u{1f}%(committerdate:unix)\u{1f}%(refname:short)%09%(upstream)%09%(upstream:track,nobracket)";
    let listed = git(top, &["for-each-ref", "--sort=-committerdate", format, "refs/heads"])?;
    let branch = |line: &str| {
        let mut fields = line.splitn(4, '\u{1f}');
        let (tip, worktree, at, rest) = (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
        let name = rest.split('\t').next()?.to_owned();
        Some(Branch {
            track: parse_tracking(rest).get(&name).copied(),
            name,
            tip: tip.to_owned(),
            worktree: Some(PathBuf::from(worktree)).filter(|path| !path.as_os_str().is_empty()),
            at: at.parse().ok()?,
        })
    };
    Ok(listed.lines().filter_map(branch).collect())
}

/// 只在 remote 上、本機還沒有同名的分支（`origin/feature`）
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn remote_only(top: &Path) -> Outcome<Vec<String>> {
    let local = crate::branches(top)?;
    let listed = git(top, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:lstrip=2)", "refs/remotes"])?;
    let missing = |name: &&str| {
        name.split_once('/').is_some_and(|(_, branch)| branch != "HEAD" && !local.iter().any(|known| known == branch))
    };
    Ok(listed.lines().filter(missing).map(str::to_owned).collect())
}

fn find(top: &Path, name: &str) -> Outcome<Branch> {
    let missing = || Problem::Refused(trf!("There is no branch {name}", name));
    list(top)?.into_iter().find(|one| one.name == name).ok_or_else(missing)
}

fn free(top: &Path, one: &Branch) -> Outcome {
    match &one.worktree {
        Some(place) if place != top => Err(Problem::Refused(trf!(
            "{branch} is checked out in {place}",
            branch = one.name,
            place = place.display()
        ))),
        _ => Ok(()),
    }
}

/// 切到本機分支，或 `origin/feature` 這種只在 remote 上的（開一個同名的跟著它）。
/// 沒 commit 的改動會跟過去；會被蓋掉時 git 整個拒絕
///
/// # Errors
///
/// 沒有這個分支、別的 worktree 正在用，或 git 拒絕。
pub fn switch(top: &Path, name: &str) -> Outcome<String> {
    if let Some((_, branch)) = name.split_once('/').filter(|_| !crate::branch_exists(top, name)) {
        if !remote_only(top)?.iter().any(|one| one == name) {
            return Err(Problem::Refused(trf!("There is no branch {name}", name)));
        }
        let start = format!("refs/remotes/{name}");
        checked(&run(top, &["switch", "--track", "-c", branch, &start], &[], None)?, "git switch ")?;
        return Ok(branch.to_owned());
    }
    free(top, &find(top, name)?)?;
    checked(&run(top, &["switch", "--no-guess", name], &[], None)?, "git switch ")?;
    Ok(name.to_owned())
}

/// 從 `from`（commit 或分支，沒給是目前的 commit）開新分支；`stay` 是只開不切過去
///
/// # Errors
///
/// 名稱不合法、已經有了、`from` 不存在，或 git 拒絕。
pub fn create(top: &Path, name: &str, from: Option<&str>, stay: bool) -> Outcome {
    if !valid_name(top, name) {
        return Err(Problem::Refused(trf!("“{name}” cannot be a branch name", name)));
    }
    if crate::branch_exists(top, name) {
        return Err(Problem::Refused(trf!("There is already a branch {name}", name)));
    }
    let start = from.map(|one| {
        crate::commit_of(top, one).ok_or_else(|| Problem::Refused(trf!("There is no commit {commit}", commit = one)))
    });
    let start = start.transpose()?;
    let mut args = if stay { vec!["branch", "--no-track", name] } else { vec!["switch", "--no-track", "-c", name] };
    args.extend(start.as_deref());
    checked(&run(top, &args, &[], None)?, if stay { "git branch " } else { "git switch " }).map(drop)
}

/// 只改本機的分支名稱；目前簽出的、別的 worktree 簽出的也能改，上游的設定跟著走
///
/// # Errors
///
/// 沒有這個分支、新名稱不合法或已經有了，或 git 拒絕（例如正在 rebase 它）。
pub fn rename(top: &Path, old: &str, new: &str) -> Outcome {
    find(top, old)?;
    if !valid_name(top, new) {
        return Err(Problem::Refused(trf!("“{name}” cannot be a branch name", name = new)));
    }
    // 照清單比對完整的名稱：在不分大小寫的磁碟上，`show-ref` 會把只差大小寫的當成已經有了
    if list(top)?.iter().any(|one| one.name == new) {
        return Err(Problem::Refused(trf!("There is already a branch {name}", name = new)));
    }
    // 只改大小寫時 `-m` 會說已經有了；別的情況不強制，才不會蓋掉另一個分支
    let flag = if old.eq_ignore_ascii_case(new) { "-M" } else { "-m" };
    checked(&run(top, &["branch", flag, "--", old, new], &[], None)?, "git branch ").map(drop)
}

/// `name` 的上游（`origin/name`）；沒設是 `None`
#[must_use]
pub fn upstream_of(top: &Path, name: &str) -> Option<String> {
    let reference = format!("refs/heads/{name}");
    let found = git(top, &["for-each-ref", "--format=%(upstream:short)", &reference]).ok()?;
    Some(found).filter(|upstream| !upstream.is_empty())
}

/// 能合併進目前分支的那一個
///
/// # Errors
///
/// 沒有這個分支，或它就是目前的分支。
pub fn mergeable(top: &Path, name: &str) -> Outcome<Branch> {
    let one = find(top, name)?;
    if one.worktree.as_deref() == Some(top) {
        return Err(Problem::Refused(tr("This is the current branch").to_owned()));
    }
    Ok(one)
}

/// 把 `name` 合併進目前分支。有衝突就停在那裡
///
/// # Errors
///
/// 沒有這個分支、它就是目前的分支，或 git 失敗（包括衝突）。
pub fn merge(top: &Path, name: &str) -> Outcome {
    mergeable(top, name)?;
    checked(&run(top, &["merge", "--no-edit", name], &[], None)?, "git merge ").map(drop)
}

/// 刪除本機分支，回傳它最後的 commit（用它可以再開回來）。內容還沒進預設分支的要 `force`
///
/// # Errors
///
/// 沒有這個分支、有 checkout 正在用、還沒合併而沒有 `force`，或 git 失敗。
pub fn delete(top: &Path, name: &str, force: bool) -> Outcome<String> {
    let one = find(top, name)?;
    if one.worktree.as_deref() == Some(top) {
        return Err(Problem::Refused(tr("This is the current branch; switch to another one first").to_owned()));
    }
    free(top, &one)?;
    if !force && crate::merged_into(top, name).is_none() {
        return Err(Problem::Refused(trf!("{name} has not been merged into the default branch", name)));
    }
    git(top, &["branch", "-D", "--", name])?;
    Ok(one.tip)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::{create, delete, list, merge, remote_only, rename, switch, upstream_of};
    use crate::rewrite::amend;
    use crate::sync::{Halted, halted};

    fn git(top: &Path, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        assert!(Command::new("git").arg("-C").arg(top).args(who).args(args).status().unwrap().success(), "{args:?}");
    }

    #[test]
    fn branches_can_be_made_switched_merged_and_deleted() {
        let root = tempfile::tempdir().unwrap();
        let place = fs::canonicalize(root.path()).unwrap();
        let top = place.join("repo");
        git(&place, &["init", "-q", "-b", "main", "repo"]);
        git(&top, &["config", "user.name", "t"]);
        git(&top, &["config", "user.email", "t@t"]);
        let save = |text: &str| {
            fs::write(top.join("a.txt"), text).unwrap();
            git(&top, &["add", "."]);
            git(&top, &["commit", "-qm", text]);
        };
        save("one");
        let names = || list(&top).unwrap().into_iter().map(|one| one.name).collect::<Vec<_>>();
        for (bad, why) in [("-x", "cannot be"), ("a b", "cannot be"), ("main", "already")] {
            assert!(create(&top, bad, None, false).unwrap_err().to_string().contains(why), "{bad}");
        }
        create(&top, "feature/x", None, false).unwrap();
        create(&top, "spare", Some("main"), true).unwrap();
        assert!(create(&top, "none", Some("nope"), true).unwrap_err().to_string().contains("no commit"));
        save("two");
        assert_eq!(names()[0], "feature/x");
        assert_eq!(list(&top).unwrap()[0].worktree.as_deref(), Some(top.as_path()));

        // 目前的、還沒合併的都不刪；合併之後可以，回傳的 commit 開得回來
        assert!(delete(&top, "feature/x", true).unwrap_err().to_string().contains("current"));
        switch(&top, "main").unwrap();
        assert!(delete(&top, "feature/x", false).unwrap_err().to_string().contains("not been merged"));
        merge(&top, "feature/x").unwrap();
        assert_eq!(fs::read_to_string(top.join("a.txt")).unwrap(), "two");
        let tip = delete(&top, "feature/x", false).unwrap();
        create(&top, "feature/x", Some(&tip), true).unwrap();

        // 別的 worktree 正在用的不切過去、不刪
        git(&top, &["worktree", "add", "-q", "../other", "spare"]);
        assert!(list(&top).unwrap().iter().any(|one| one.name == "spare" && one.elsewhere(&top)));
        assert!(switch(&top, "spare").unwrap_err().to_string().contains("checked out in"));
        assert!(delete(&top, "spare", true).unwrap_err().to_string().contains("checked out in"));

        // 衝突停在一半；沒 commit 的改動會被蓋掉時不切
        switch(&top, "feature/x").unwrap();
        save("three");
        switch(&top, "main").unwrap();
        save("four");
        fs::write(top.join("a.txt"), "dirty").unwrap();
        assert!(switch(&top, "feature/x").is_err());
        git(&top, &["checkout", "-q", "a.txt"]);
        assert!(merge(&top, "feature/x").is_err());
        assert_eq!(halted(&top), Some(Halted::Merge));
    }

    #[test]
    fn a_rename_changes_only_the_local_name() {
        let root = tempfile::tempdir().unwrap();
        let place = fs::canonicalize(root.path()).unwrap();
        git(&place, &["init", "-q", "--bare", "-b", "main", "origin"]);
        git(&place, &["clone", "-q", "origin", "repo"]);
        let top = place.join("repo");
        git(&top, &["config", "commit.gpgsign", "false"]);
        git(&top, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&top, &["switch", "-qc", "work"]);
        git(&top, &["push", "-qu", "origin", "work"]);
        git(&top, &["worktree", "add", "-q", "-b", "spare", "../other"]);
        for (old, new, why) in [
            ("nope", "x", "no branch"),
            ("work", "a b", "cannot be"),
            ("work", "-x", "cannot be"),
            ("work", "spare", "already"),
            ("work", "work", "already"),
        ] {
            assert!(rename(&top, old, new).unwrap_err().to_string().contains(why), "{old} {new}");
        }
        // 目前的、別的 worktree 正在用的都能改；只改大小寫也行
        rename(&top, "work", "renamed").unwrap();
        rename(&top, "spare", "Spare").unwrap();
        let names: Vec<_> = list(&top).unwrap().into_iter().map(|one| (one.name, one.worktree.is_some())).collect();
        assert!(
            names.contains(&("renamed".to_owned(), true)) && names.contains(&("Spare".to_owned(), true)),
            "{names:?}"
        );
        assert_eq!(upstream_of(&top, "renamed").as_deref(), Some("origin/work"));
        // 推上去的 commit 改了名稱之後一樣不能改寫
        assert!(amend(&top, "again").unwrap_err().to_string().contains("already on the remote"));
    }

    #[test]
    fn a_branch_that_is_only_on_the_remote_is_followed() {
        let root = tempfile::tempdir().unwrap();
        let place = fs::canonicalize(root.path()).unwrap();
        git(&place, &["init", "-q", "-b", "main", "origin"]);
        git(&place.join("origin"), &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&place.join("origin"), &["branch", "their/work"]);
        git(&place, &["clone", "-q", "origin", "repo"]);
        let top = place.join("repo");
        assert_eq!(remote_only(&top).unwrap(), ["origin/their/work"]);
        assert!(switch(&top, "origin/nope").unwrap_err().to_string().contains("no branch"));
        assert_eq!(switch(&top, "origin/their/work").unwrap(), "their/work");
        assert_eq!(remote_only(&top).unwrap(), Vec::<String>::new());
        assert!(list(&top).unwrap().iter().any(|one| one.name == "their/work" && one.track.is_some()));
    }
}
