//! Git 分頁的按鈕：訊息框下面的、收進「⋯」的，與請 AI 做的。

use super::Git;
use crate::actions::inspect::{Overview, Target};
use crate::gui::addons::tabs::review::button;
use am_core::locale::tr;
use am_git::sync::{self, Operation};
use am_plugin::Action;

/// 訊息框下面的按鈕：平常是 commit，有東西要推送、拉取時才多那兩顆；停在一半的合併、rebase、cherry-pick、revert 時換成繼續與放棄。
/// 第二個是收進「⋯」的，包括現在沒事做的推送與拉取；第三個是目前的分支
pub(super) fn commands(git: &Git, target: &Target, overview: &Overview) -> (Vec<Action>, Vec<Action>, String) {
    let top = target.top.as_deref().unwrap_or(&target.directory);
    let busy = git.network.busy().is_some();
    let found = sync::upstream(top);
    let staged = overview.changes.iter().any(|one| one.staged.is_some());
    let commit = Action::new("commit", tr("Commit")).disabled(!staged || git.message.trim().is_empty() || busy);
    let resume = |title: &str| Action::new("continue", title).disabled(busy);
    let (first, label) = match sync::unfinished(top) {
        Some(Operation::Merge) => (commit, tr("Abort merge…")),
        Some(Operation::Rebase) => (resume(tr("Continue rebase")), tr("Abort rebase…")),
        Some(Operation::CherryPick) => (resume(tr("Continue cherry-pick")), tr("Abort cherry-pick…")),
        Some(Operation::Revert) => (resume(tr("Continue revert")), tr("Abort revert…")),
        None => {
            // 沒有上游的分支還沒推送過
            let unpushed = found.track.is_none();
            let track = found.track.unwrap_or_default();
            let titled = |name: &str, arrow: char, count: u32| {
                if count == 0 { name.to_owned() } else { format!("{name} {arrow}{count}") }
            };
            let disabled = busy || found.branch.is_empty();
            let push = Action::new("push", titled(tr("Push"), '↑', track.ahead)).disabled(disabled);
            let pull = Action::new("pull", titled(tr("Pull"), '↓', track.behind)).disabled(disabled);
            let mut commands = vec![commit];
            let mut idle = Vec::new();
            for (needed, one) in [(unpushed || track.ahead > 0, push), (track.behind > 0, pull)] {
                if needed { commands.push(one) } else { idle.push(one) }
            }
            idle.push(Action::new("fetch", tr("Fetch")).disabled(busy));
            idle.push(Action::new("switch-to", tr("Switch branch…")).disabled(busy));
            idle.push(Action::new("new-branch", tr("New branch…")).disabled(busy));
            if !overview.changes.is_empty() {
                idle.push(Action::new("ask-stash", tr("Stash changes…")).disabled(busy));
            }
            // 已經推送的不能改寫
            if unpushed || track.ahead > 0 {
                idle.push(Action::new("amend", tr("Amend last commit…")).disabled(busy));
                idle.push(Action::new("undo", tr("Undo last commit…")).disabled(busy));
            }
            idle.extend(always(git));
            return (commands, idle, found.branch);
        }
    };
    (vec![first, Action::new("ask-abort", label).disabled(busy)], always(git), found.branch)
}

fn always(git: &Git) -> Vec<Action> {
    vec![
        Action::new("tree", if git.saved.tree { tr("Show as list") } else { tr("Show as tree") }),
        Action::new("compare-choose", tr("Compare with another branch…")),
        Action::new("remote", tr("Open remote on the web")),
        Action::new("refresh", tr("Refresh")),
    ]
}

/// 請 AI 寫訊息、看改動
pub(super) fn assistants(git: &Git, target: &Target) -> Vec<Action> {
    let mut found = Vec::new();
    if git.context.enabled("ai-commit") {
        let busy = git.writing.busy().is_some();
        found.push(Action {
            checked: busy,
            disabled: busy,
            ..Action::new("generate", tr("Write a commit message with AI")).icon("sparkles")
        });
    }
    found.extend(button(&git.context, &target.clone().into()));
    found
}
