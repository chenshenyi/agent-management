//! 把合併過的 MR 的改動 cherry-pick 或 revert 到目前分支：問網站它變成哪些 commit，缺的抓下來，在本機用 git 做。
//! 只在本機 commit，不推送。

use std::path::Path;

use jiff::Timestamp;

use crate::actions::inspect::Target;
use crate::actions::worktree::jj;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::pull::merge::{self, Landed};
use am_git::rewrite::{self, Apply, Linear};
use am_git::sync;

fn refused<T>(reason: impl Into<String>) -> Outcome<T> {
    Err(Problem::Refused(reason.into()))
}

/// 本機沒有的 commit 先抓：先更新目標分支（合併之後多半就在上面），還缺的直接抓那一個
fn fetch(top: &Path, base: &str, commits: &[&str]) -> Outcome {
    let missing = || commits.iter().filter(|one| am_git::commit_of(top, one).is_none());
    if missing().next().is_none() {
        return Ok(());
    }
    // 目標分支可能已經刪掉了；抓不到也還有下面那一步
    drop(am_forge::execute(sync::fetch(top, &[base])?, None));
    for commit in missing() {
        am_forge::execute(sync::fetch_commit(top, commit)?, None)
            .map_err(|reason| Problem::Fatal(trf!("Could not fetch: {reason}", reason)))?;
    }
    Ok(())
}

/// 網站說的 commit 跟本機的是不是同一個改動：rebase 合併保留作者時間與訊息
fn same(one: &Linear, listed: &merge::Commit) -> bool {
    let at = listed.authored.parse::<Timestamp>().map(Timestamp::as_second);
    at.is_ok_and(|at| at == one.authored) && one.subject == listed.subject.trim()
}

/// GitHub 合併成單一父節點時分不出 squash 與 rebase：拿目標分支上以它結尾的那幾個跟 MR 的 commit 對。
/// 全部對得上是 rebase；最後那一個跟 MR 的哪一個都對不上是 squash；其他的不猜
fn on_github(top: &Path, landed: &Landed) -> Outcome<Vec<String>> {
    let merge = landed.merge.clone();
    fetch(top, &landed.base, &[&merge])?;
    if rewrite::is_merge(top, &merge) || (landed.commits.len() == 1 && !landed.more) {
        return Ok(vec![merge]);
    }
    let unsure = || {
        refused(tr(
            "Cannot tell which commits this MR became on the target branch (squashed or rebased); cherry-pick or revert them one by one",
        ))
    };
    // 列不完就比不出來：清單的最後一個不是 MR 的最後一個
    if landed.more {
        return unsure();
    }
    let chain = rewrite::first_parents(top, &merge, landed.commits.len())?;
    let pairs = || chain.iter().zip(&landed.commits);
    if chain.len() == landed.commits.len() && pairs().all(|(one, listed)| same(one, listed)) {
        return Ok(chain.into_iter().map(|one| one.hash).collect());
    }
    match chain.last() {
        Some(tip) if !landed.commits.iter().any(|listed| same(tip, listed)) => Ok(vec![merge]),
        _ => unsure(),
    }
}

/// GitLab 有 merge commit 就用它，不然是 squash 出來的那一個，都沒有是 fast-forward：MR 的 commit 本身就在目標分支上
fn on_gitlab(top: &Path, landed: &Landed) -> Outcome<Vec<String>> {
    if let Some(one) = [&landed.merge, &landed.squash].into_iter().find(|one| !one.is_empty()) {
        fetch(top, &landed.base, &[one])?;
        return Ok(vec![one.clone()]);
    }
    if landed.more || landed.commits.is_empty() {
        return refused(tr("This MR has too many commits to list, or none; apply them one by one"));
    }
    let commits: Vec<&str> = landed.commits.iter().map(|one| one.hash.as_str()).collect();
    fetch(top, &landed.base, &commits)?;
    Ok(commits.into_iter().map(str::to_owned).collect())
}

/// 第 `number` 個 MR 的改動套到目前分支
pub fn request(target: &Target, forge: Forge, number: u64, how: Apply) -> Outcome<String> {
    let top = target.repository()?;
    let reference = format!("{}{number}", forge.sigil());
    jj::refuse(
        top,
        match how {
            Apply::CherryPick => "jj duplicate <revisions> -B @",
            Apply::Revert => "jj revert -r <revisions> -B @",
        },
    )?;
    // 本機的狀態不行就不必連網
    rewrite::ready(top)?;
    let landed = merge::landed(top, forge, number).map_err(Problem::Fatal)?;
    if !landed.merged {
        return refused(trf!("{reference} is not merged", reference));
    }
    let commits = match forge {
        Forge::GitHub if !landed.merge.is_empty() => on_github(top, &landed)?,
        Forge::GitHub => return refused(trf!("The site does not say what {reference} was merged as", reference)),
        Forge::GitLab => on_gitlab(top, &landed)?,
    };
    rewrite::apply(top, how, &commits)?;
    let branch = sync::upstream(top).branch;
    Ok(match how {
        Apply::CherryPick => trf!("Cherry-picked {reference} onto {branch}", reference, branch),
        Apply::Revert => trf!("Reverted {reference} on {branch}", reference, branch),
    })
}
