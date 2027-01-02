//! 命令指到的畫面上的地方：右側欄的分頁、快速跳轉找什麼。

use super::groups;
use am_core::locale::tr;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// 右側欄的分頁
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    Files,
    Search,
    #[value(help = tr("Changes of the git repo, and the commit message"))]
    Git,
    #[value(help = tr("What the branch changed compared with its parent"))]
    Compare,
    Branches,
    #[value(help = tr("Stashed changes"))]
    Stashes,
    #[value(help = tr("Commits of the branch, or of every branch with the graph"))]
    History,
    Todo,
    #[value(help = tr("Quick commands"))]
    Quick,
    #[value(help = tr("Heavy commands waiting in line"))]
    Heavy,
    #[value(help = tr("What development tools left behind, and how much space it takes"))]
    Cleanup,
    Bookmarks,
    #[value(help = tr("CLAUDE.md files, rules and what Claude Code remembered"))]
    Memory,
    #[value(help = tr("Waiting for approval"))]
    Approval,
    #[value(help = tr("MRs of the repo, on GitHub or GitLab"))]
    Mr,
    #[value(help = tr("Notifications waiting for you on GitHub and GitLab, of all repos"))]
    Inbox,
    Issue,
    Pipeline,
    Milestone,
    #[value(help = tr("Releases of the repo, on GitHub or GitLab"))]
    Release,
    #[value(help = tr("Tags of the git repo"))]
    Tag,
    /// 以前一家一個分頁，舊的腳本還這樣叫
    #[value(hide = true)]
    Github,
    #[value(hide = true)]
    Gitlab,
    #[value(help = tr("iOS simulators and Android emulators, in an iOS or Android project"))]
    Devices,
    #[value(help = tr("Only with a session selected: snapshots before each message and what that turn changed"))]
    Snapshots,
}

impl Tab {
    /// 是哪個 plugin 的；「裝置」由兩個 plugin 交內容
    pub const fn plugin(self) -> &'static str {
        groups::owner(self.feature())
    }

    /// 功能的代號
    pub const fn feature(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Search => "search",
            Self::Git => "git",
            Self::Compare => "compare",
            Self::Branches => "branches",
            Self::Stashes => "stashes",
            Self::History => "history",
            Self::Todo => "todo",
            Self::Quick => "quick",
            Self::Heavy => "heavy",
            Self::Cleanup => "cleanup",
            Self::Bookmarks => "bookmarks",
            Self::Memory => "memory",
            Self::Approval => "approval",
            Self::Mr | Self::Github | Self::Gitlab => "mr",
            Self::Inbox => "inbox",
            Self::Issue => "issue",
            Self::Pipeline => "pipeline",
            Self::Milestone => "milestone",
            Self::Release => "release",
            Self::Tag => "tag",
            Self::Devices => "devices",
            Self::Snapshots => "snapshots",
        }
    }
}

/// 快速跳轉找什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum JumpTo {
    #[value(help = tr("Folders, repos, worktrees and sessions (Cmd+K)"))]
    Places,
    #[value(help = tr("Files in the selected folder (Cmd+P)"))]
    Files,
    #[value(help = tr("What was said in all conversations (Shift+Cmd+F)"))]
    Chats,
}

impl JumpTo {
    /// 做這件事的 plugin
    pub const fn plugin(self) -> &'static str {
        match self {
            Self::Places | Self::Files => "jump",
            Self::Chats => "chats",
        }
    }
}
