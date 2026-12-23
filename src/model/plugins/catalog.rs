// 全部 plugin 的目錄。`build.rs` 也 `include!` 這個檔來算每個 plugin 的行數，所以只放資料、不寫 `//!`、不引用 `am-core` 以外的東西。

use am_core::locale::{Msg, fixed, msg, msg_in};

/// 一個功能單位
#[derive(Debug, Clone, Copy)]
pub struct Plugin {
    pub id: &'static str,
    pub title: Msg,
    pub description: Msg,
    /// 做 plugin 的人定的分類，使用者不能改
    pub tags: &'static [Msg],
    /// 屬於它的原始檔（相對 repo 根目錄），行數是畫面上的「大小」
    pub sources: &'static [&'static str],
    /// 這些 plugin 停用時它也不作用
    pub requires: &'static [&'static str],
}

const fn plugin(
    id: &'static str,
    title: Msg,
    description: Msg,
    tags: &'static [Msg],
    sources: &'static [&'static str],
) -> Plugin {
    Plugin { id, title, description, tags, sources, requires: &[] }
}

// 右側欄分頁的那幾個
include!("tabs.rs");
// 對話頁上的
include!("conversation.rs");

pub const PLUGINS: [Plugin; 37] = [
    plugin(
        "agent",
        msg("Background runs"),
        msg("Run tasks in the background with claude, queue messages, and handle running out of quota"),
        &[msg("Core"), fixed("claude")],
        &[
            "src/actions/session/run.rs",
            "src/actions/session/queue.rs",
            "src/actions/session/carry.rs",
            "src/gui/main/queue.rs",
            "src/model/session/claude.rs",
            "src/actions/session/approval.rs",
            "crates/features/chat/src/approval.rs",
            "crates/features/chat/src/transcripts.rs",
            "crates/features/chat/src/turns.rs",
            "src/model/session/marks.rs",
            "src/model/background.rs",
            "src/actions/session/deliver.rs",
            "src/actions/background/mod.rs",
            "src/actions/background/queued.rs",
            "src/actions/conversation/mod.rs",
            "src/actions/conversation/export.rs",
            "src/actions/conversation/allowed.rs",
            "src/actions/conversation/modes.rs",
            "src/actions/conversation/plan.rs",
            "src/cli/conversation.rs",
            "crates/features/chat/src/activity.rs",
            "crates/features/chat/src/export.rs",
            "crates/features/chat/src/rules.rs",
            "src/gui/main/conversation/insight.rs",
            "ui/pages/conversation/insight.slint",
            "ui/pages/conversation/ask.slint",
            "ui/pages/conversation/model.slint",
            "src/gui/settings/claude/allowed.rs",
            "ui/pages/settings/claude/allowed.slint",
        ],
    ),
    plugin(
        "open-with",
        msg("Open with"),
        msg("Take over conversations in a terminal; open folders and files in the apps you choose"),
        &[msg("Core"), msg("Terminal")],
        &["src/actions/session/open.rs", "src/actions/session/attach.rs", "src/gui/main/handover.rs"],
    ),
    plugin(
        "past",
        msg("Past conversations"),
        msg("List the conversations Claude Code had in this folder; resume them or move them to the Trash"),
        &[fixed("claude"), msg("Main area")],
        &["src/actions/session/past.rs", "src/gui/inspector/past.rs"],
    ),
    plugin(
        "completion",
        msg("Command and file completion"),
        msg("Type / in the input box for claude commands, or @ to pick a file"),
        &[fixed("claude"), msg("Main area")],
        &[
            "crates/features/chat/src/completion.rs",
            "src/actions/commands.rs",
            "src/gui/main/completion.rs",
            "ui/controls/completion.slint",
        ],
    ),
    plugin(
        "markdown",
        msg("Markdown replies"),
        msg("Show the last reply formatted as markdown"),
        &[msg("Main area")],
        &[
            "crates/features/markdown/src/lib.rs",
            "crates/features/markdown/src/inline.rs",
            "src/gui/main/conversation/reply.rs",
            "ui/pages/conversation/markdown.slint",
        ],
    ),
    plugin(
        "highlight",
        msg("Syntax highlighting"),
        msg(
            "The engine that colors code in files and replies; each language is a data plugin in the marketplace (`lang-*`)",
        ),
        &[msg("Main area"), msg("Syntax highlighting")],
        &[
            "crates/features/highlight/src/lib.rs",
            "crates/features/highlight/src/files.rs",
            "src/actions/plugins/scan.rs",
            "src/cli/app/scan.rs",
            "src/gui/highlight.rs",
            "src/gui/settings/scan.rs",
            "ui/pages/settings/scan.slint",
        ],
    ),
    plugin(
        "turns",
        msg("Conversation pages"),
        msg("One question per page: the message you sent and every reply after it, with paging back"),
        &[msg("Main area"), fixed("claude")],
        &["src/gui/main/conversation/turns.rs", "ui/pages/conversation/turns.slint"],
    ),
    plugin(
        "theme",
        msg("Themes"),
        msg(
            "Switch colors to another theme: the default one or an installed theme plugin. All colors are semantic, so syntax highlighting changes too",
        ),
        &[msg("Appearance"), msg("Settings")],
        &[
            "crates/features/theme/src/lib.rs",
            "crates/features/theme/src/names.rs",
            "crates/features/theme/src/contrast.rs",
            "crates/features/theme/default.toml",
            "src/actions/look/theme.rs",
            "src/gui/theme.rs",
            "ui/theme.slint",
        ],
    ),
    plugin(
        "locale",
        msg("Languages"),
        msg(
            "Switch the language of the whole app: English, or an installed language plugin. Other plugins can follow it or use a language of their own",
        ),
        &[msg("Appearance"), msg("Settings")],
        &[
            "crates/core/src/locale.rs",
            "crates/features/market/src/locale.rs",
            "src/actions/look/locale.rs",
            "src/actions/plugins/locales.rs",
            "src/cli/app/language.rs",
            "src/gui/locale.rs",
            "src/gui/settings/locales.rs",
            "ui/pages/settings/locales.slint",
        ],
    ),
    plugin(
        "quote",
        msg("Send to input"),
        msg("Select text in a file and bring it to the input box"),
        &[msg("Main area")],
        &["crates/features/chat/src/quote.rs", "src/gui/main/conversation/quote.rs", "ui/controls/quote.slint"],
    ),
    plugin(
        "pick",
        msg("Pick and mark"),
        msg(
            "For debugging: click anywhere in the window to mark it and see which elements are there, then describe the change you want and send it to an agent as text",
        ),
        &[msg("Debug")],
        &["src/gui/dialogs/pick.rs", "ui/dialogs/pick.slint"],
    ),
    plugin(
        "viewer",
        msg("File and diff viewer"),
        msg("See files, images, diffs and commits in the main area"),
        &[msg("Main area"), msg("Files")],
        &[
            "crates/features/diff/src/lib.rs",
            "crates/features/explorer/src/picture.rs",
            "src/gui/inspector/viewer/picture.rs",
            "src/gui/inspector/viewer/mod.rs",
            "ui/pages/viewer/viewer.slint",
            "ui/pages/viewer/picture.slint",
        ],
    ),
    plugin(
        "files",
        msg_in("tab", "Files"),
        msg("The file tree and file actions in the right sidebar"),
        &[msg("Right sidebar"), msg("Files")],
        &[
            "crates/features/explorer/src/files.rs",
            "src/actions/fileops.rs",
            "src/cli/work/fileops.rs",
            "src/gui/addons/tabs/files.rs",
        ],
    ),
    CONTEXT,
    SEARCH,
    GIT,
    AI_COMMIT,
    SNAPSHOTS,
    TODO,
    JUMP,
    CHATS,
    COMMENTS,
    QUICK,
    PUEUE,
    BOOKMARKS,
    WEBVIEW,
    SAFARI_COOKIES,
    APPROVAL,
    GITHUB,
    GITLAB,
    plugin(
        "attention",
        msg("Waiting for you"),
        msg(
            "One list of everything waiting for you in all folders: sessions that need an answer, failed or finished, and items waiting for approval",
        ),
        &[msg("Left sidebar"), msg("Main area")],
        &[
            "src/actions/session/attention.rs",
            "src/cli/work/waiting.rs",
            "src/gui/main/monitors/attention.rs",
            "ui/pages/waiting.slint",
        ],
    ),
    Plugin {
        requires: &["attention"],
        ..plugin(
            "notify",
            msg("Notifications"),
            msg(
                "A macOS notification when a background session finishes, fails or needs an answer, or something new waits for approval, and the number on the Dock icon",
            ),
            &[msg("System")],
            &["crates/notify/src/lib.rs"],
        )
    },
    plugin(
        "tracking",
        msg("Ahead and behind"),
        msg("Show on sidebar cards how many commits a branch differs from its upstream"),
        &[msg("Left sidebar"), fixed("git")],
        &["src/gui/main/monitors/tracking.rs"],
    ),
    plugin(
        "usage",
        msg("Usage and quota"),
        msg("The subscription quota in the status bar and the usage page"),
        &[msg("Status bar"), fixed("claude")],
        &[
            "crates/features/usage/src/lib.rs",
            "crates/features/usage/src/quota.rs",
            "crates/features/usage/src/limits.rs",
            "src/actions/usage.rs",
            "src/cli/app/usage.rs",
            "src/gui/main/monitors/usage.rs",
            "ui/pages/usage.slint",
        ],
    ),
    plugin(
        "system",
        msg("System performance"),
        msg("CPU, memory, disk, network and battery in the status bar"),
        &[msg("Status bar"), msg("System")],
        &[
            "crates/features/system/src/metrics/mod.rs",
            "crates/features/system/src/metrics/disk.rs",
            "crates/features/system/src/metrics/energy.rs",
            "crates/features/system/src/metrics/host.rs",
            "crates/features/system/src/metrics/network.rs",
            "crates/features/system/src/metrics/registry.rs",
            "crates/features/system/src/performance/mod.rs",
            "crates/features/system/src/performance/readings.rs",
            "crates/features/system/src/performance/text.rs",
            "crates/features/system/src/status.rs",
            "src/actions/system.rs",
            "src/cli/app/system.rs",
        ],
    ),
    plugin(
        "awake",
        msg("Keep awake"),
        msg("Keep the computer awake when you need it"),
        &[msg("Status bar"), msg("System")],
        &["crates/features/system/src/awake.rs"],
    ),
    plugin(
        "workspaces",
        fixed("Workspaces"),
        msg("The sidebar tree of imported folders, repos and worktrees"),
        &[msg("Core"), msg("Left sidebar")],
        &[
            "src/model/workspace/mod.rs",
            "src/model/workspace/scan.rs",
            "src/model/workspace/tree.rs",
            "src/model/workspace/arrange.rs",
            "src/actions/worktree/mod.rs",
            "src/actions/worktree/clean.rs",
            "src/actions/worktree/prepare.rs",
            "src/cli/work/workspace.rs",
            "src/gui/main/cards.rs",
            "src/gui/main/drag.rs",
            "ui/pages/sidebar.slint",
            "ui/pages/tree.slint",
        ],
    ),
];
