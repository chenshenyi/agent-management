//! 每個命令屬於哪些 plugin：其中一個被移除時就拒絕。全部列出來、不用 `_`：加了命令，編譯器會要你決定它屬於誰。

use super::Action;
use super::app::plugin::Plugin;
use super::claude::Claude;
use super::work::{
    fileops::File,
    forge::{Host, Hosted},
    git::Git,
    jump::Find,
    quick::Quick,
    remark::Comment,
    workspace::Worktree,
};
use crate::actions::claude;
use crate::actions::edit;
use crate::actions::plugins::host;
use crate::actions::remark::ai;
use crate::actions::remote::review;
use crate::actions::web::terminals;
use crate::actions::worktree::{blame, trace};
use am_forge::Forge;

/// 要用到的 plugin；空的是核心命令，一直都能用
#[expect(clippy::too_many_lines, reason = "一個命令一個分支，是完整的清單")]
pub fn owners(action: &Action) -> Vec<&'static str> {
    let owner = match action {
        Action::Git(action) => return git_owners(action),
        Action::Talk(talk) => return talk.owner().into_iter().collect(),
        Action::Plugin(Plugin::Scan(_)) => "highlight",
        Action::Show(args) if args.conversation() => "turns",
        Action::Worktree(Worktree::Clean { .. }) => "worktree-clean",
        // 照送給視窗的命令檢查（`Command::plugins`）
        Action::Ui(_)
        | Action::Root(_)
        | Action::Worktree(_)
        | Action::Tree { .. }
        | Action::New(_)
        | Action::Watch(_)
        | Action::Send(_)
        | Action::Queue { .. }
        | Action::Open { .. }
        | Action::Answer(_)
        | Action::Rm { .. }
        | Action::Rename { .. }
        | Action::Options(_)
        | Action::Folder { .. }
        | Action::CopyPath { .. }
        | Action::Terminal { .. }
        | Action::OpenFile { .. }
        | Action::Config { .. }
        | Action::Shortcuts { .. }
        | Action::Paths
        // 找到是哪個 extension 之後才查
        | Action::Extension(_)
        | Action::Probe
        | Action::Run { .. }
        | Action::Attach { .. }
        | Action::Hook { .. }
        | Action::Plugin(_)
        | Action::Show(_)
        // 送出前的確認也用
        | Action::Claude(Claude::Trust { .. })
        // `keep` 是照顧背景指令的那個行程：worktree 的準備步驟也用
        | Action::Quick(Quick::Keep { .. }) => return Vec::new(),
        Action::History { .. } | Action::Forget { .. } | Action::Adopt { .. } => "past",
        Action::Report { .. } => "pick",
        Action::Comment(Comment::Ai(_)) => ai::PLUGIN,
        Action::Comment(_) => "comments",
        Action::Todo(_) => "todo",
        Action::Quick(_) => "quick",
        Action::Heavy(action) => return action.owner().into_iter().collect(),
        Action::Browse(browse) => browse.owner(),
        Action::Shell(_) => terminals::PLUGIN,
        Action::Claude(_) => claude::PLUGIN,
        Action::Memory(_) => claude::memory::PLUGIN,
        Action::Device(action) => return action.owner().into_iter().collect(),
        Action::Approval(_) => "approval",
        Action::Waiting(_) | Action::Mute { .. } => "attention",
        Action::File(File::Write { .. }) => edit::PLUGIN,
        Action::File(_) => "files",
        Action::Look(action) => action.owner(),
        Action::Forge(action) => return forge_owners(action),
        Action::Find(Find::Jump(_)) => "jump",
        Action::Find(Find::Chats(_)) => "chats",
        Action::Usage { .. } => "usage",
        Action::Commands { .. } => "completion",
        Action::Theme(_) => "theme",
        Action::Language(_) => "locale",
    };
    vec![owner]
}

fn git_owners(action: &Git) -> Vec<&'static str> {
    match action {
        Git::Message { .. } => vec!["git", "ai-commit"],
        Git::Blame { .. } | Git::History { .. } => vec![blame::PLUGIN],
        Git::Trace { .. } => vec![trace::PLUGIN],
        Git::Tracking { .. }
        | Git::Remote { .. }
        | Git::Status { .. }
        | Git::Diff { .. }
        | Git::Stage { .. }
        | Git::Unstage { .. }
        | Git::Commit { .. }
        | Git::Push { .. }
        | Git::Pull { .. }
        | Git::Fetch { .. }
        | Git::Branch(_)
        | Git::Compare { .. }
        | Git::Restack { .. }
        | Git::Stash(_)
        | Git::Discard { .. }
        | Git::Undo { .. }
        | Git::Revert { .. }
        | Git::CherryPick { .. }
        | Git::Log { .. }
        | Git::Show { .. }
        | Git::Files { .. } => vec!["git"],
    }
}

fn forge_owners(action: &Hosted) -> Vec<&'static str> {
    // 改網站的提出核可卡片
    let mr = |asked: &Host| {
        let proposes = matches!(asked, Host::Request(one) if one.proposes());
        if proposes { vec!["mr", "approval"] } else { vec!["mr"] }
    };
    // 側欄卡片的 MR 不用 MR 分頁那個 extension
    let on = |forge, asked: &Host| {
        if matches!(asked, Host::Latest { .. }) { vec![host(forge)] } else { [vec![host(forge)], mr(asked)].concat() }
    };
    match action {
        Hosted::Mr(action) => mr(action),
        Hosted::Issue(action) if action.proposes() => vec!["issue", "approval"],
        Hosted::Issue(_) => vec!["issue"],
        Hosted::Inbox(_) => vec!["inbox"],
        Hosted::Milestone(action) if action.proposes() => vec!["milestone", "approval"],
        Hosted::Milestone(_) => vec!["milestone"],
        Hosted::Release(action) if action.proposes() => vec!["release", "approval"],
        Hosted::Release(_) => vec!["release"],
        Hosted::Pipeline(action) if action.proposes() => vec!["pipeline", "approval"],
        Hosted::Pipeline(_) => vec!["pipeline"],
        Hosted::Tag(_) => vec!["tag"],
        Hosted::Github(action) => on(Forge::GitHub, action),
        Hosted::Gitlab(action) => on(Forge::GitLab, action),
        Hosted::Review(_) => vec![review::PLUGIN],
    }
}
