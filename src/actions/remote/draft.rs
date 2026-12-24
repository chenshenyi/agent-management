//! 請 AI 依目前分支的 commit 起草 MR，放進「等待核可」，使用者看過才送出。要連網也要等 claude，在背景執行緒叫。

use std::path::Path;

use crate::actions::inspect::{self, Target};
use crate::actions::{Context, approval, config, plugins};
use crate::model::approval::{Content, Item};
use am_core::file::read_inside;
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::prompt;
use am_forge::{Forge, MrState};
use am_git::sync;

const PROMPT: Msg = msg(
    "Write the title and description of a merge request for the commits and diff the user gives you.\nThe first line is the title (70 characters or fewer, no prefix such as “Title:”). After a blank line comes the description in Markdown: what changes and why, and how it was tested if the commits say so. Do not invent tests, issue numbers or facts.\nUse the language of the commit messages. If a template is given, fill it in as the description.\nOutput only the title and the description: no explanation and no code block around it.",
);

/// 範本最大多少位元組
const TEMPLATE_BYTES: u64 = 64 * 1024;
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
    let top = target.repository()?;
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
    // 內容會送進提示：指到 repo 外面的、太大的都不用
    let read = |name: &&str| read_inside(top, &top.join(name), TEMPLATE_BYTES).ok().flatten();
    let template = TEMPLATES.iter().find_map(read).unwrap_or_default();
    let input = prompt::request(&template, &messages, &files, &patch);
    let written = inspect::ask(context, &config::config_for(context, top), PROMPT.tr(), &input)?;
    let (title, body) = prompt::split(&written);
    let wording = Content { title, body, branch, base, commit: tip, ..Content::default() };
    approval::add(context, top, kind(forge), wording, None)
}
