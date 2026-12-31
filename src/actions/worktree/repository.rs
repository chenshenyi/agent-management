//! Git 分頁與 `git` 命令對本機 repo 做的事：分支、收起來的改動、改寫最後一個 commit（做完回傳一句話）與所有分支的線圖。

use std::collections::BTreeSet;
use std::ffi::OsStr;

use crate::actions::inspect::Target;
use crate::actions::worktree::jj;
use crate::actions::{Context, approval};
use crate::model::approval::Item;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_explorer::git::graph::{self, Head, Label, Node, Row};
use am_git::rewrite::{self, Apply, idle};
use am_git::sync::{self, halted};
use am_git::{branches, history, stash};

pub fn switch(target: &Target, name: &str) -> Outcome<String> {
    let top = target.repository()?;
    idle(top)?;
    jj::refuse(top, &format!("jj new {name}"))?;
    let branch = branches::switch(top, name)?;
    Ok(trf!("Switched to {branch}", branch))
}

/// 從 `from`（沒給是目前的 commit）開分支；`stay` 是不切過去
pub fn create(target: &Target, name: &str, from: Option<&str>, stay: bool) -> Outcome<String> {
    let top = target.repository()?;
    let name = name.trim();
    // 只建分支不切過去，jj 會當成新的 bookmark
    if !stay {
        jj::refuse(top, &format!("jj bookmark create {name} -r @-"))?;
    }
    branches::create(top, name, from, stay)?;
    Ok(if stay { trf!("Created {name}", name) } else { trf!("Created {name} and switched to it", name) })
}

/// 這個分支推上 remote 過沒有：有的話改名之後要說 remote 上的不變
pub fn on_remote(target: &Target, name: &str) -> Outcome<bool> {
    let top = target.repository()?;
    let follows = branches::upstream_of(top, name).is_some_and(|one| one.ends_with(&format!("/{name}")));
    Ok(follows || sync::pushed(top, name).is_some())
}

/// 改本機的分支名稱。側欄靠工作區檔案的修改時間知道要重掃
pub fn rename(context: &Context, target: &Target, old: &str, new: &str) -> Outcome<String> {
    let top = target.repository()?;
    let new = new.trim();
    let remote = on_remote(target, old)?;
    branches::rename(top, old, new)?;
    context.workspace.update(|_| Ok(()))?;
    let mut said = vec![trf!("Renamed {old} to {new}", old, new)];
    if remote {
        said.push(trf!(
            "Only the local branch was renamed: the remote still has {old}, and pushing makes a new branch {new}",
            old,
            new
        ));
    }
    // 卡片上寫的是要推到 remote 的哪個分支，提出之後不改
    let waiting = |one: &Item| one.content.branch == old && one.state.waiting();
    let cards = approval::list(context, Some(top))?.iter().filter(|one| waiting(one)).count();
    if cards > 0 {
        said.push(trn!(
            count = cards,
            "{count} card waiting in Approvals still uses the name {old}"
                | "{count} cards waiting in Approvals still use the name {old}",
            old
        ));
    }
    Ok(said.join(". "))
}

/// 合併進目前分支。有衝突就停在那裡，不自動解
pub fn merge(target: &Target, name: &str) -> Outcome<String> {
    let top = target.repository()?;
    idle(top)?;
    jj::refuse(top, &format!("jj new @- {name}"))?;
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
    let top = target.repository()?;
    jj::refuse(top, "jj squash")?;
    rewrite::amend(top, message)
}

/// 回傳收回的那個 commit 的訊息
pub fn undo(target: &Target) -> Outcome<String> {
    let top = target.repository()?;
    jj::refuse(top, "jj squash --from @- --into @")?;
    rewrite::undo(top)
}

/// 做一個跟 `hash` 相反的 commit。有衝突就停在那裡，用 `remote::resume`、`remote::abort` 接著做或放棄
pub fn revert(target: &Target, hash: &str) -> Outcome<String> {
    let top = target.repository()?;
    jj::refuse(top, &format!("jj revert -r {hash} -B @"))?;
    rewrite::apply(top, Apply::Revert, &[hash.to_owned()])?;
    Ok(tr("Made a commit that undoes it").to_owned())
}

/// 把 `hash` 的改動做成目前分支上的一個新 commit；衝突的處理同 [`revert`]
pub fn cherry_pick(target: &Target, hash: &str) -> Outcome<String> {
    let top = target.repository()?;
    jj::refuse(top, &format!("jj duplicate {hash} -B @"))?;
    rewrite::apply(top, Apply::CherryPick, &[hash.to_owned()])?;
    Ok(tr("Cherry-picked onto this branch").to_owned())
}

/// 所有分支最近的 commit 與畫線圖要的東西；三個清單一一對應
#[derive(Debug)]
pub struct Graph {
    pub commits: Vec<Node>,
    pub rows: Vec<Row>,
    pub labels: Vec<Vec<Label>>,
    /// 目前分支（正在看的 worktree 的 HEAD）包含的 commit
    pub current: BTreeSet<String>,
}

pub fn graph(target: &Target, limit: usize) -> Outcome<Graph> {
    let top = target.repository()?;
    let checkouts = history::checkouts(top)?;
    let hashes: Vec<&str> = checkouts.iter().map(|one| one.head.as_str()).collect();
    let mut found = graph::parse(&history::log_branches(top, &hashes, limit)?);
    // 正在看的那個 worktree 一定要在圖上
    if let Some(here) = checkouts.iter().find(|one| one.here)
        && !found.iter().any(|one| one.hash == here.head)
    {
        let known: BTreeSet<String> = found.iter().map(|one| one.hash.clone()).collect();
        // 還沒有 commit 的分支讀不到，略過
        let own = history::log_head(top, &here.head, limit.min(20)).unwrap_or_default();
        found.extend(graph::parse(&own).into_iter().filter(|one| !known.contains(&one.hash)));
    }
    let commits = graph::ordered(found);
    let heads: Vec<Head<'_>> = checkouts
        .iter()
        .map(|one| Head {
            folder: one.path.file_name().and_then(OsStr::to_str).unwrap_or_default(),
            hash: &one.head,
            branch: &one.branch,
            here: one.here,
        })
        .collect();
    let labels = commits.iter().map(|commit| graph::labels(commit, &heads)).collect();
    let current = heads
        .iter()
        .find(|one| one.here)
        .map_or_default(|one| graph::ancestors(&commits, one.hash).into_iter().map(str::to_owned).collect());
    Ok(Graph { rows: graph::layout(&commits), labels, current, commits })
}
