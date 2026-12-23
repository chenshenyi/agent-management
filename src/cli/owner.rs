//! 每個命令屬於哪些 plugin：其中一個被移除時就拒絕。全部列出來、不用 `_`：加了命令，編譯器會要你決定它屬於誰。

use super::Action;
use super::app::{panel::Ui, plugin::Plugin};
use super::web::Browse;
use super::work::{inspect, jump::Find, quick::Quick};
use crate::actions::plugins::host;
use am_forge::Forge;

/// 要用到的 plugin；空的是核心命令，一直都能用
pub fn owners(action: &Action) -> Vec<&'static str> {
    let owner = match action {
        Action::Ui(action) => return panel(action).into_iter().collect(),
        Action::Git(inspect::Git::Message { .. }) => return vec!["git", "ai-commit"],
        Action::Plugin(Plugin::Scan(_)) => "highlight",
        Action::Show(args) if args.conversation() => "turns",
        Action::Root(_)
        | Action::Worktree(_)
        | Action::Tree { .. }
        | Action::New(_)
        | Action::List
        | Action::Send { .. }
        | Action::Queue { .. }
        | Action::Open { .. }
        | Action::Continue { .. }
        | Action::Stop { .. }
        | Action::Answer(_)
        | Action::Rm { .. }
        | Action::Rename { .. }
        | Action::Options(_)
        | Action::Folder { .. }
        | Action::CopyPath { .. }
        | Action::Terminal { .. }
        | Action::OpenFile { .. }
        | Action::Config { .. }
        | Action::Shortcuts
        | Action::Paths
        | Action::Probe
        | Action::Run { .. }
        | Action::Attach { .. }
        | Action::Hook { .. }
        | Action::Plugin(_)
        | Action::Show(_)
        // `keep` 是照顧背景指令的那個行程，worktree 的準備步驟也用
        | Action::Quick(Quick::Keep { .. }) => return Vec::new(),
        Action::History { .. } | Action::Forget { .. } | Action::Adopt { .. } => "past",
        Action::Report { .. } => "pick",
        Action::Snapshots { .. } => "snapshots",
        Action::Comment(_) => "comments",
        Action::Todo(_) => "todo",
        Action::Quick(_) => "quick",
        Action::Pueue(_) => "pueue",
        Action::Browse(Browse::Bookmark(_)) => "bookmarks",
        Action::Browse(Browse::Web(_)) => "webview",
        Action::Browse(Browse::Cookies(_)) => "safari-cookies",
        Action::Approval(_) => "approval",
        Action::Waiting(_) | Action::Mute { .. } => "attention",
        Action::File(_) | Action::Look(inspect::Look::Files(_)) => "files",
        Action::Look(inspect::Look::Search(_)) => "search",
        Action::Github(_) => host(Forge::GitHub),
        Action::Gitlab(_) => host(Forge::GitLab),
        Action::Find(Find::Jump(_)) => "jump",
        Action::Find(Find::Chats(_)) => "chats",
        Action::Git(_) => "git",
        Action::Usage { .. } => "usage",
        Action::System { .. } => "system",
        Action::Commands { .. } => "completion",
        Action::Theme(_) => "theme",
        Action::Language(_) => "locale",
    };
    vec![owner]
}

/// 操作視窗的命令
const fn panel(action: &Ui) -> Option<&'static str> {
    Some(match action {
        Ui::Select { .. }
        | Ui::Deselect
        | Ui::Toggle { .. }
        | Ui::Settings { .. }
        | Ui::Rescan
        | Ui::Restart
        | Ui::Filter { .. }
        | Ui::Show { .. }
        | Ui::Hide { .. }
        | Ui::Width { .. }
        | Ui::PluginTab { .. }
        | Ui::View { .. }
        | Ui::Commit { .. }
        | Ui::Queue { .. }
        | Ui::Source { .. }
        | Ui::Wrap { .. }
        | Ui::Display { .. }
        | Ui::Diff { .. } => return None,
        Ui::Tab { tab } => tab.plugin(),
        Ui::Jump { to } => to.plugin(),
        Ui::ScanLanguages => "highlight",
        Ui::Pick { .. } => "pick",
        Ui::Usage => "usage",
        Ui::Waiting => "attention",
        Ui::Turn { .. } => "turns",
        Ui::Compose { .. } => "quote",
        Ui::Awake { .. } => "awake",
        Ui::SearchView { .. } => "search",
        Ui::ChangesView { .. } | Ui::Section { .. } | Ui::Split { .. } => "git",
        Ui::Comments { .. } => "comments",
    })
}
