//! MR 的總覽裡連到別處的：檢查的 log 與會關掉的 issue 在 App 裡看得到就不開網頁。

use std::path::Path;

use super::super::issue;
use super::Requests;
use crate::actions::Context;
use am_forge::Forge;
use am_forge::board::{Current, Entry};
use am_plugin::{JobLog, Jump, Response};

/// 點了檢查或合併後會關掉的 issue：管它的 extension 開著就在 App 裡看。回傳接走了沒有
pub(super) fn inside(tab: &Requests, directory: &Path, url: &str, response: &mut Response) -> bool {
    let Some(current) = tab.current(directory) else {
        return false;
    };
    let failed = current.failed.iter().find(|one| one.url == url).and_then(|one| one.job.parse().ok());
    let listed = tab.detail(directory).and_then(|one| one.checks.into_iter().find(|one| one.url == url));
    let job = failed.or_else(|| listed.map(|one| one.id).filter(|id| *id > 0));
    if let Some(job) = job.filter(|_| tab.context.enabled("pipeline")) {
        let gitlab = tab.forge == Forge::GitLab;
        response.log = Some(JobLog { repository: directory.to_path_buf(), gitlab, job });
        return true;
    }
    let closed = current.closes.iter().find(|one| one.url == url && same_repo(&current.request.url, url));
    response.page = closed.and_then(|one| shown_issue(&tab.context, one));
    response.page.is_some()
}

/// 在中間欄看一個 issue；管它的 extension 沒開是 `None`
pub(super) fn shown_issue(context: &Context, one: &Entry) -> Option<Jump> {
    let number = one.reference.trim_start_matches('#').parse().ok()?;
    context.enabled("issue").then(|| issue::opens(number))
}

/// 合併過，之後沒有新的 commit：沒有東西可以再開一個 MR
pub(super) fn nothing_new(directory: &Path, current: &Current) -> bool {
    !current.merged.is_empty() && am_git::commit_of(directory, "HEAD").is_some_and(|head| head == current.head)
}

/// issue 跟 MR 在同一個 repo：別的 repo 的號碼在 issue 分頁裡是另一個 issue
pub(super) fn same_repo(request: &str, issue: &str) -> bool {
    let repository = ["/-/merge_requests/", "/pull/"].iter().find_map(|mark| Some(request.split_once(mark)?.0));
    repository.is_some_and(|one| issue.strip_prefix(one).is_some_and(|rest| rest.starts_with('/')))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use am_forge::board::Current;

    use super::{nothing_new, same_repo};

    #[test]
    fn a_merged_branch_can_open_another_mr_only_after_a_new_commit() {
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
            assert!(Command::new("git").arg("-C").arg(root.path()).args(who).args(args).status().unwrap().success());
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let head = am_git::commit_of(root.path(), "HEAD").unwrap();
        let merged = Current { merged: "abc".to_owned(), head: head.clone(), ..Current::default() };
        assert!(nothing_new(root.path(), &merged));
        assert!(!nothing_new(root.path(), &Current { head, ..Current::default() }), "closed without merging");
        git(&["commit", "-q", "--allow-empty", "-m", "two"]);
        assert!(!nothing_new(root.path(), &merged));
    }

    #[test]
    fn an_issue_of_another_repo_is_not_looked_up_here() {
        let github = "https://github.com/o/r/pull/4";
        assert!(same_repo(github, "https://github.com/o/r/issues/2"));
        assert!(!same_repo(github, "https://github.com/o/r2/issues/2"));
        let gitlab = "https://gitlab.com/g/s/r/-/merge_requests/4";
        assert!(same_repo(gitlab, "https://gitlab.com/g/s/r/-/work_items/2"));
        assert!(!same_repo(gitlab, "https://gitlab.com/g/s/-/issues/2"));
        assert!(!same_repo("", "https://github.com/o/r/issues/2"));
    }
}
