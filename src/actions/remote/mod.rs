//! 推送、拉取目前分支。都要連網，在背景執行緒叫。

pub mod apply;
mod draft;
pub mod feedback;
pub mod hosting;
pub mod inbox;
pub mod pipeline;
pub mod release;
pub mod request;
pub mod requested;
pub mod review;
pub mod tag;
pub mod tracker;
pub mod watch;

use super::inspect::Target;
use crate::actions::worktree::jj;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_git::rewrite;
use am_git::sync::{self, Operation};
pub use draft::{DRAFTING, Opening, base, draft, drafted, opening, refuse_second, template};

/// 推送目前分支，不強推；remote 比較新時失敗，要先拉取
pub fn push(target: &Target) -> Outcome<String> {
    let top = target.repository()?;
    jj::refuse(top, "jj git push")?;
    let branch = sync::upstream(top).branch;
    am_forge::execute(sync::push(top)?, None)
        .map_err(|reason| Problem::Fatal(trf!("Could not push: {reason}", reason)))?;
    Ok(trf!("Pushed {branch}", branch))
}

/// 拉取目前分支。有衝突就停在那裡，不自動解
pub fn pull(target: &Target) -> Outcome<String> {
    let top = target.repository()?;
    if sync::unfinished(top).is_some() {
        return Err(Problem::Refused(
            tr("A merge or rebase is still unfinished here; finish it or abort it first").to_owned(),
        ));
    }
    jj::refuse(top, "jj git fetch")?;
    let before = am_git::commit_of(top, "HEAD");
    if let Err(reason) = am_forge::execute(sync::pull(top)?, None) {
        if sync::halted(top).is_some() {
            return Err(Problem::Refused(
                tr("There are conflicts, so the pull stopped halfway. Resolve them, stage the files and commit (or let an agent do it), or abort the merge").to_owned(),
            ));
        }
        return Err(Problem::Fatal(trf!("Could not pull: {reason}", reason)));
    }
    let done = if am_git::commit_of(top, "HEAD") == before { tr("Already up to date") } else { tr("Pulled") };
    Ok(done.to_owned())
}

/// 更新本機記得的 remote 分支；不動本機的分支與檔案
pub fn fetch(target: &Target) -> Outcome<String> {
    let top = target.repository()?;
    am_forge::execute(sync::fetch(top, &[])?, None)
        .map_err(|reason| Problem::Fatal(trf!("Could not fetch: {reason}", reason)))?;
    let behind = sync::upstream(top).track.map_or(0, |track| track.behind);
    Ok(if behind == 0 {
        tr("Fetched; nothing new for this branch").to_owned()
    } else {
        trn!(behind, "Fetched; {behind} new commit to pull" | "Fetched; {behind} new commits to pull")
    })
}

/// 衝突解好、暫存之後接著做完 rebase、cherry-pick 或 revert
pub fn resume(target: &Target) -> Outcome<String> {
    let top = target.repository()?;
    let operation = sync::unfinished(top).filter(|one| *one != Operation::Merge);
    let Some(operation) = operation else {
        return Err(Problem::Refused(tr("There is no unfinished rebase, cherry-pick or revert").to_owned()));
    };
    if operation == Operation::Rebase {
        am_forge::execute(sync::resume(top), None).map_err(|reason| {
            Problem::Refused(trf!("Could not continue; stage the resolved files first: {reason}", reason))
        })?;
    } else {
        rewrite::resume(top, operation)?;
    }
    Ok(match operation {
        Operation::CherryPick => tr("The cherry-pick is done"),
        Operation::Revert => tr("The revert is done"),
        Operation::Merge | Operation::Rebase => tr("The rebase is done"),
    }
    .to_owned())
}

/// 放棄停在一半的合併、rebase、cherry-pick 或 revert，回到開始之前
pub fn abort(target: &Target) -> Outcome<String> {
    Ok(match sync::abort(target.repository()?)? {
        Operation::CherryPick => tr("The cherry-pick was abandoned"),
        Operation::Revert => tr("The revert was abandoned"),
        Operation::Merge | Operation::Rebase => tr("Back to where it was before the merge"),
    }
    .to_owned())
}
