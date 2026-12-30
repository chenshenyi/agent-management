//! 子 worktree 跟上父分支（restack）：先看會怎麼接、能不能動手，再用 `git rebase` 接。
//! 父分支是誰照「跟父分支比」（`compare::against`）。Git 分頁、側欄右鍵與 `git restack` 共用。

use std::path::Path;

use super::{compare, containing, jj, refuse_busy};
use crate::actions::Context;
use crate::actions::session::past;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_git::branches::restack::{self, Commit, Forecast, Plan};
use am_git::{changes, rewrite};

/// 清單最多列幾個 commit
const LISTED: usize = 8;

#[derive(Debug, Clone)]
pub struct Preview {
    pub parent: String,
    pub branch: String,
    pub plan: Plan,
    /// 不落後時沒有東西可以模擬
    pub forecast: Forecast,
    /// 現在不動手的原因
    pub blocked: Option<String>,
}

fn listed(commits: &[Commit]) -> impl Iterator<Item = String> {
    let more = commits.len().saturating_sub(LISTED);
    let lines = commits.iter().take(LISTED).map(|one| format!("  {} {}", one.short, one.subject));
    lines.chain((more > 0).then(|| trn!(more, "  …and {more} more" | "  …and {more} more")))
}

impl Preview {
    /// 給人看的預覽，不含擋下的原因與強制推送的提醒
    pub fn lines(&self) -> Vec<String> {
        let parent = &self.parent;
        let mut lines = vec![trn!(
            count = self.plan.behind,
            "{branch} is {count} commit behind {parent}" | "{branch} is {count} commits behind {parent}",
            branch = self.branch,
            parent
        )];
        if self.plan.behind == 0 {
            return lines;
        }
        lines.push(if self.plan.replay.is_empty() {
            trf!("It has no commits of its own; it just moves to {parent}", parent)
        } else {
            trn!(
                count = self.plan.replay.len(),
                "{count} commit of its own is replayed on top:" | "{count} commits of its own are replayed on top:"
            )
        });
        lines.extend(listed(&self.plan.replay));
        if !self.plan.left_out.is_empty() {
            lines.push(trf!("Not replayed, because {parent} no longer has them as they were:", parent));
            lines.extend(listed(&self.plan.left_out));
        }
        match &self.forecast {
            Forecast::Clean => lines.push(tr("Trying them one at a time found no conflicts").to_owned()),
            Forecast::Conflicts(clash) => {
                lines
                    .push(trf!("Replaying would stop at “{commit}” with conflicts in:", commit = clash.commit.subject));
                lines.extend(clash.files.iter().map(|file| format!("  {file}")));
            }
            Forecast::Unknown => lines.push(
                tr("This version of git cannot tell ahead of time; on a conflict everything is put back").to_owned(),
            ),
        }
        lines
    }

    /// 接完之後要強制推送時的提醒
    pub fn warning(&self) -> Option<&'static str> {
        let published = self.plan.published && self.plan.behind > 0;
        published.then(|| {
            tr("Some of it is already on the remote. Afterwards only a force push gets it there, and this app never does that for you")
        })
    }
}

/// 有 agent、準備步驟或 AI review 在這個 worktree 裡跑
fn busy(context: &Context, top: &Path) -> Outcome<Option<String>> {
    let sessions = context.store.list()?;
    let inside: Vec<&Session> =
        sessions.iter().filter(|one| containing(&one.directory).as_deref() == Some(top)).collect();
    match refuse_busy(context, top, &inside) {
        Err(Problem::Refused(reason)) => return Ok(Some(reason)),
        other => other?,
    }
    Ok(past::any_open(context, top).then(|| tr("Claude Code is open in this worktree; end it first").to_owned()))
}

fn blocked(context: &Context, top: &Path, parent: &str, plan: &Plan, forecast: &Forecast) -> Outcome<Option<String>> {
    if plan.behind == 0 {
        return Ok(Some(trf!("Already up to date with {parent}", parent)));
    }
    if let Some(reason) = busy(context, top)? {
        return Ok(Some(reason));
    }
    let reason = if !changes::status(top)?.is_empty() {
        tr("There are uncommitted changes; commit or stash them first").to_owned()
    } else if plan.merges {
        tr("This branch has merge commits of its own, which a rebase would flatten; do it by hand").to_owned()
    } else if let Some(path) = &plan.overwritten {
        trf!("{path} is in the way and would be overwritten; move it away first", path)
    } else if matches!(forecast, Forecast::Conflicts(_)) {
        tr("It would conflict; rebase by hand to resolve the conflicts").to_owned()
    } else {
        return Ok(None);
    };
    Ok(Some(reason))
}

/// 什麼都不改。`top` 是 checkout 的根目錄
///
/// # Errors
///
/// 有停在一半的 git 操作、沒有切在分支上、自己就是父分支或沒有父分支（`Refused`），或 git 失敗。
pub fn preview(context: &Context, top: &Path) -> Outcome<Preview> {
    rewrite::idle(top)?;
    jj::refuse(top, "jj rebase -b @ --onto <parent>")?;
    let against = compare::against(context, top, None)?.ok_or_else(compare::nothing)?;
    let refused = |reason: &str| Err(Problem::Refused(reason.to_owned()));
    if against.branch.is_empty() {
        return refused(tr("No branch is checked out here"));
    }
    if against.own {
        return refused(tr("This is the parent branch itself"));
    }
    let name = &against.name;
    // `--fork-point` 要看那個 ref 的 reflog；同名的 tag 不能搶走
    let full = [format!("refs/heads/{name}"), format!("refs/remotes/{name}")]
        .into_iter()
        .find(|one| am_git::commit_of(top, one).is_some())
        .unwrap_or_else(|| name.clone());
    let plan = restack::plan(top, &full)?;
    let forecast = if plan.behind > 0 { restack::forecast(top, &plan)? } else { Forecast::Clean };
    let blocked = blocked(context, top, name, &plan, &forecast)?;
    Ok(Preview { parent: against.name, branch: against.branch, plan, forecast, blocked })
}

/// 側欄上掛在 `top` 底下、現在落後它的分支
fn behind_below(context: &Context, top: &Path, branch: &str) -> Vec<String> {
    let Ok(workspace) = context.workspace.load() else {
        return Vec::new();
    };
    let below = workspace.parents.keys().filter(|child| child.is_dir() && workspace.parent_of(child) == Some(top));
    below
        .filter_map(|child| {
            let found = compare::against(context, child, None).ok()??;
            let behind = found.name == branch && restack::behind(child, &found.base).ok()? > 0;
            behind.then_some(found.branch)
        })
        .collect()
}

/// 接上去，回傳做了什麼。動手前全部重查一次
///
/// # Errors
///
/// [`preview`] 的失敗、有擋下的原因，或 rebase 沒做成（已經復原）。
pub fn run(context: &Context, top: &Path) -> Outcome<String> {
    let found = preview(context, top)?;
    if let Some(reason) = found.blocked {
        return Err(Problem::Refused(reason));
    }
    restack::rebase(top, &found.plan.onto, &found.plan.fork)?;
    let mut lines = vec![trf!("Restacked {branch} onto {parent}", branch = found.branch, parent = found.parent)];
    lines.extend(found.warning().map(str::to_owned));
    let below = behind_below(context, top, &found.branch);
    lines.extend(below.iter().map(|branch| trf!("{branch} below it is now behind too; restack it next", branch)));
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests;
