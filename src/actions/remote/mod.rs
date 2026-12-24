//! 推送、拉取，以及請 AI 起草 MR（放進「等待核可」，使用者看過才送出）。都要連網或等 claude，在背景執行緒叫。

pub mod feedback;
pub mod request;
pub mod requested;
pub mod review;

use std::fs;
use std::path::Path;

use super::inspect::{self, Target};
use super::{Context, approval, config, plugins};
use crate::model::approval::{Content, Item};
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::prompt;
use am_forge::{Forge, MrState};
use am_git::sync::{self, Halted};

fn top(target: &Target) -> Outcome<&Path> {
    target.top.as_deref().ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))
}

/// 推送目前分支，不強推；remote 比較新時失敗，要先拉取
pub fn push(target: &Target) -> Outcome<String> {
    let top = top(target)?;
    let branch = sync::upstream(top).branch;
    am_forge::execute(sync::push(top)?, None)
        .map_err(|reason| Problem::Fatal(trf!("Could not push: {reason}", reason)))?;
    Ok(trf!("Pushed {branch}", branch))
}

/// 拉取目前分支。有衝突就停在那裡，不自動解
pub fn pull(target: &Target) -> Outcome<String> {
    let top = top(target)?;
    if sync::halted(top).is_some() {
        return Err(Problem::Refused(
            tr("A merge or rebase is still unfinished here; finish it or abort it first").to_owned(),
        ));
    }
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

/// 衝突解好、暫存之後接著做完 rebase
pub fn resume(target: &Target) -> Outcome<String> {
    let top = top(target)?;
    if sync::halted(top) != Some(Halted::Rebase) {
        return Err(Problem::Refused(tr("There is no unfinished rebase").to_owned()));
    }
    am_forge::execute(sync::resume(top), None).map_err(|reason| {
        Problem::Refused(trf!("Could not continue; stage the resolved files first: {reason}", reason))
    })?;
    Ok(tr("The rebase is done").to_owned())
}

/// 放棄停在一半的合併或 rebase，回到開始之前
pub fn abort(target: &Target) -> Outcome<String> {
    sync::abort(top(target)?)?;
    Ok(tr("Back to where it was before the merge").to_owned())
}

const PROMPT: Msg = msg(
    "Write the title and description of a merge request for the commits and diff the user gives you.\nThe first line is the title (70 characters or fewer, no prefix such as “Title:”). After a blank line comes the description in Markdown: what changes and why, and how it was tested if the commits say so. Do not invent tests, issue numbers or facts.\nUse the language of the commit messages. If a template is given, fill it in as the description.\nOutput only the title and the description: no explanation and no code block around it.",
);

/// 各家放 MR 範本的地方
const TEMPLATES: [&str; 5] = [
    ".github/pull_request_template.md",
    ".github/PULL_REQUEST_TEMPLATE.md",
    "pull_request_template.md",
    "docs/pull_request_template.md",
    ".gitlab/merge_request_templates/Default.md",
];

const fn kind(forge: Forge) -> &'static str {
    match forge {
        Forge::GitHub => "github:pr",
        Forge::GitLab => "gitlab:mr",
    }
}

/// 起草 MR 要用到的 plugin：AI 寫、放進「等待核可」
pub const DRAFTING: [&str; 2] = ["ai-commit", "approval"];

/// 這個分支的 MR 是不是已經起草、還在等核可
pub fn drafted(context: &Context, top: &Path, forge: Forge, branch: &str) -> bool {
    let waiting = |one: &Item| one.kind == kind(forge) && one.content.branch == branch && one.state.waiting();
    approval::list(context, Some(top)).is_ok_and(|all| all.iter().any(waiting))
}

/// 能不能替 `branch` 開 MR：不能是預設分支本身。回傳合併進哪裡：(本機認得的名稱, 分支名稱)
pub fn base(top: &Path, branch: &str) -> Option<(String, String)> {
    let known = sync::default_branch(top)?;
    let name = known.strip_prefix("origin/").unwrap_or(&known).to_owned();
    (!branch.is_empty() && name != branch).then_some((known, name))
}

/// 請 AI 依目前分支的 commit 寫標題與內文，放進「等待核可」
pub fn draft(context: &Context, target: &Target, forge: Forge) -> Outcome<Item> {
    DRAFTING.iter().try_for_each(|id| plugins::require(context, id))?;
    let refused = |reason: String| Err(Problem::Refused(reason));
    let top = top(target)?;
    let branch = sync::upstream(top).branch;
    let Some((known, base)) = base(top, &branch) else {
        return refused(tr("Switch to the branch you want to merge first; this is the default branch").to_owned());
    };
    if drafted(context, top, forge, &branch) {
        return refused(trf!("An MR for {branch} is already waiting in Approvals", branch));
    }
    if let Some(one) = am_forge::lookup(top, &branch, forge)
        && matches!(one.state, MrState::Open | MrState::Draft)
    {
        return refused(trf!("{branch} already has an MR: {url}", branch, url = one.url));
    }
    let tip = am_git::commit_of(top, &format!("refs/heads/{branch}"))
        .ok_or_else(|| Problem::Refused(trf!("{branch} has no commits yet", branch)))?;
    let messages = sync::messages(top, &known, &tip)?;
    if messages.trim().is_empty() {
        return refused(trf!("{branch} has no commits that are not in {base} yet", branch, base));
    }
    let (files, patch) = sync::since(top, &known, &tip)?;
    let template = TEMPLATES.iter().find_map(|name| fs::read_to_string(top.join(name)).ok()).unwrap_or_default();
    let input = prompt::request(&template, &messages, &files, &patch);
    let written = inspect::ask(context, &config::config_for(context, top), PROMPT.tr(), &input)?;
    let (title, body) = prompt::split(&written);
    let wording = Content { title, body, branch, base, commit: tip, ..Content::default() };
    approval::add(context, top, kind(forge), wording, None)
}
