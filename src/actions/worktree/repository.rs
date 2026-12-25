//! Git 分頁與 `git` 命令對本機 repo 做的事：分支、收起來的改動、改寫最後一個 commit。做完回傳一句話。

use crate::actions::inspect::Target;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::rewrite::{self, idle};
use am_git::sync::{self, halted};
use am_git::{branches, stash};

pub fn switch(target: &Target, name: &str) -> Outcome<String> {
    let top = target.repository()?;
    idle(top)?;
    let branch = branches::switch(top, name)?;
    Ok(trf!("Switched to {branch}", branch))
}

/// 從 `from`（沒給是目前的 commit）開分支；`stay` 是不切過去
pub fn create(target: &Target, name: &str, from: Option<&str>, stay: bool) -> Outcome<String> {
    let top = target.repository()?;
    let name = name.trim();
    branches::create(top, name, from, stay)?;
    Ok(if stay { trf!("Created {name}", name) } else { trf!("Created {name} and switched to it", name) })
}

/// 合併進目前分支。有衝突就停在那裡，不自動解
pub fn merge(target: &Target, name: &str) -> Outcome<String> {
    let top = target.repository()?;
    idle(top)?;
    let before = am_git::commit_of(top, "HEAD");
    if let Err(problem) = branches::merge(top, name) {
        if halted(top).is_some() {
            return Err(Problem::Refused(
                tr("There are conflicts, so the merge stopped halfway. Resolve them, stage the files and commit (or let an agent do it), or abort the merge").to_owned(),
            ));
        }
        return Err(problem);
    }
    let current = sync::upstream(top).branch;
    if am_git::commit_of(top, "HEAD") == before {
        return Ok(trf!("{current} already has everything in {name}", current, name));
    }
    Ok(trf!("Merged {name} into {current}", name, current))
}

pub fn delete(target: &Target, name: &str, force: bool) -> Outcome<String> {
    let tip = branches::delete(target.repository()?, name, force)?;
    let short = tip.get(..10).unwrap_or(&tip);
    Ok(trf!("Deleted {name}; its last commit was {short}", name, short))
}

pub fn stash(target: &Target, message: &str) -> Outcome<String> {
    stash::save(target.repository()?, message)?;
    Ok(tr("Stashed the changes").to_owned())
}

/// 放回來；`keep` 是收起來的那一份也留著
pub fn unstash(target: &Target, hash: &str, keep: bool) -> Outcome<String> {
    let top = target.repository()?;
    stash::apply(top, hash)?;
    if !keep {
        stash::drop_one(top, hash)?;
    }
    Ok(tr("Put the stashed changes back").to_owned())
}

pub fn drop_stash(target: &Target, hash: &str) -> Outcome<String> {
    stash::drop_one(target.repository()?, hash)?;
    // 還沒被 git 清掉之前，用這個 hash 找得回來
    let short = hash.get(..10).unwrap_or(hash);
    Ok(trf!("Dropped the stash {short}", short))
}

pub fn amend(target: &Target, message: &str) -> Outcome<String> {
    rewrite::amend(target.repository()?, message)
}

/// 回傳收回的那個 commit 的訊息
pub fn undo(target: &Target) -> Outcome<String> {
    rewrite::undo(target.repository()?)
}

pub fn revert(target: &Target, hash: &str) -> Outcome<String> {
    rewrite::revert(target.repository()?, hash)?;
    Ok(tr("Made a commit that undoes it").to_owned())
}
