//! 可以改的設定。視窗的設定頁與命令列的 `config` 都照這張表。

mod change;
mod names;
mod pages;
mod parts;

pub use change::{change, values};
pub use names::value_name;
pub use pages::{
    ALLOWED, CLAUDE_PLUGINS, CLAUDE_VERSION, GROUPS, MCP, PLUGIN_GROUP, SHORTCUTS, SKILLS, holds, is_global, page_ids,
    page_owner,
};
pub use parts::{PARTS, Part};

use super::plugins;
use crate::system::config::IN_WINDOW;
use am_core::locale::{Msg, fixed, msg};
use am_market::external;

/// Claude Code `--permission-mode` 接受的值
pub const PERMISSION_MODES: [&str; 6] = ["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"];
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const OPEN_IN: [&str; 2] = ["app", IN_WINDOW];
const WHEN_DENIED: [&str; 3] = ["ask", "terminal", "notice"];
const ON_LIMIT: [&str; 2] = ["resume", "notice"];
const ENTRYPOINTS: [&str; 2] = ["default", "agent-management"];
const MODELS: [&str; 4] = ["haiku", "sonnet", "opus", "fable"];
/// 各副檔名用的 App：`open.files.<副檔名>`
pub const FILES_PREFIX: &str = "open.files.";
/// agent 不問就能用的本程式指令
pub const ALLOW: &str = "agents.allow";
/// 設定 `agents.allow` 可以填的：開 session、送訊息與查看。能執行任意指令、替使用者決定的都不在內
pub const COMMANDS: [&str; 10] = [
    "send",
    "new",
    "show",
    "list",
    "wait",
    "tree",
    "worktree note",
    "worktree status",
    "worktree add",
    "worktree current",
];
/// 合併之前要符合的
pub const REQUIRES: &str = "merge.requires";
/// 設定 `merge.requires` 可以填的：有請人 review、有人核准而且沒有人要求修改、檢查都過了
pub const CONDITIONS: [&str; 3] = ["reviewer", "approval", "checks"];
/// 移除的 plugin
pub const DISABLED: &str = "plugins.disabled";
/// 某個外部 plugin 自己選的語言：`plugins.locales.<名稱>`
pub const LOCALES_PREFIX: &str = "plugins.locales.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Choice(&'static [&'static str]),
    /// 視窗用選單，命令列可以填清單以外的值（例：完整的模型名稱）
    Suggestions(&'static [&'static str]),
    /// 一項一個值
    List,
    /// 一個多行的值
    Multiline,
    /// App 名稱或路徑
    App,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Terminal,
    Run,
    Open,
    Commit,
    Worktree,
    Merge,
    Theme,
    Language,
}

impl Section {
    /// 在 `GROUPS` 裡的代號
    pub const fn page(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Run => "run",
            Self::Open => "open",
            Self::Commit => "commit",
            Self::Worktree => "worktree",
            Self::Merge => "merge",
            Self::Theme => "theme",
            Self::Language => "locale",
        }
    }

    /// 那一頁是不是一列一個設定；主題與語系頁是自己的清單
    pub const fn has_rows(self) -> bool {
        !matches!(self, Self::Theme | Self::Language)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// 屬於哪個 plugin（`plugins::PLUGINS` 的 id）
    pub plugin: &'static str,
    pub key: &'static str,
    pub section: Section,
    pub label: Msg,
    pub help: Msg,
    pub kind: Kind,
}

const fn setting(
    (plugin, key): (&'static str, &'static str),
    section: Section,
    label: Msg,
    help: Msg,
    kind: Kind,
) -> Setting {
    Setting { plugin, key, section, label, help, kind }
}

pub const SETTINGS: [Setting; 24] = [
    setting(
        ("terminal", "terminal.open_in"),
        Section::Terminal,
        msg("Where terminals open"),
        msg("For taking over sessions and signing in. Quick commands open in the window when they can"),
        Kind::Choice(&OPEN_IN),
    ),
    setting(
        ("open-with", "terminal.app"),
        Section::Terminal,
        msg("Terminal app"),
        msg("Only “Terminal” has been tested"),
        Kind::App,
    ),
    setting(
        ("open-with", "terminal.command"),
        Section::Terminal,
        msg("Custom command"),
        msg("One argument per line, with {script}. Replaces the app above"),
        Kind::List,
    ),
    setting(("agent", "claude.model"), Section::Run, msg("Model"), fixed(""), Kind::Text),
    setting(("agent", "claude.effort"), Section::Run, fixed("Effort"), fixed(""), Kind::Suggestions(&EFFORTS)),
    setting(
        ("agent", "claude.permission_mode"),
        Section::Run,
        msg("Permission mode for background runs"),
        fixed(""),
        Kind::Choice(&PERMISSION_MODES),
    ),
    setting(
        ("agent", "claude.when_denied"),
        Section::Run,
        msg("When permission is needed"),
        msg(
            "ask: you answer on the session page; terminal: take over in a terminal (uses quota once more); notice: deny it and tell you",
        ),
        Kind::Choice(&WHEN_DENIED),
    ),
    setting(
        ("agent", ALLOW),
        Section::Run,
        msg("Commands agents may use without asking"),
        msg(
            "One per line: send, new, show, list, wait, tree, worktree note, worktree status, worktree add, worktree current",
        ),
        Kind::List,
    ),
    setting(
        ("agent", "claude.on_limit"),
        Section::Run,
        msg("When the quota runs out"),
        msg("resume: continues once the quota resets; notice: stops"),
        Kind::Choice(&ON_LIMIT),
    ),
    setting(("agent", "claude.program"), Section::Run, msg("claude executable"), msg("A name or a path"), Kind::Text),
    setting(
        ("agent", "claude.entrypoint"),
        Section::Run,
        msg("Reported client"),
        msg("default: sdk-cli, as claude -p reports itself. agent-management: this app's name (undocumented)"),
        Kind::Choice(&ENTRYPOINTS),
    ),
    setting(
        ("agent", "claude.extra_args"),
        Section::Run,
        msg("Extra arguments"),
        msg("One per line, added every time claude starts"),
        Kind::List,
    ),
    setting(
        ("open-with", "open.folder"),
        Section::Open,
        msg("Folders"),
        msg("Used by “Open folder” in the Files tab"),
        Kind::App,
    ),
    setting(
        ("open-with", "open.text"),
        Section::Open,
        msg("Plain text files"),
        msg("When no app is set for the extension; empty follows the system"),
        Kind::App,
    ),
    setting(
        ("workspaces", "worktree.copy"),
        Section::Worktree,
        msg("Files to copy"),
        msg("One path per line, relative to the repo, such as .env. Copied into each new worktree"),
        Kind::List,
    ),
    setting(
        ("workspaces", "worktree.share"),
        Section::Worktree,
        msg("Folders to share"),
        msg(
            "One path per line, relative to the repo, such as node_modules. Linked, so a change shows up in all of them",
        ),
        Kind::List,
    ),
    setting(
        ("workspaces", "worktree.command"),
        Section::Worktree,
        msg("Command to run"),
        msg("Runs in the background in each new worktree, such as npm install"),
        Kind::Multiline,
    ),
    setting(
        ("workspaces", "worktree.statuses"),
        Section::Worktree,
        msg("Statuses"),
        msg("One per line, such as in review"),
        Kind::List,
    ),
    setting(
        ("approval", REQUIRES),
        Section::Merge,
        msg("Required before merging"),
        msg(
            "One per line: reviewer (somebody was asked), approval (approved, no changes asked for), checks (all passed)",
        ),
        Kind::List,
    ),
    setting(
        ("gitlab", "gitlab.hosts"),
        Section::Merge,
        msg("GitLab hosts"),
        msg("One per line, such as git.example.com. Only needed when the name does not contain “gitlab”"),
        Kind::List,
    ),
    setting(
        ("theme", "appearance.theme"),
        Section::Theme,
        msg("Theme"),
        msg("default, or the name of an installed theme extension; pick one on the Themes page"),
        Kind::Text,
    ),
    setting(
        ("locale", "appearance.language"),
        Section::Language,
        msg("Language"),
        msg("default (English), or the name of an installed language extension; pick one on the Languages page"),
        Kind::Text,
    ),
    setting(("ai-commit", "commit.model"), Section::Commit, msg("Model"), fixed(""), Kind::Suggestions(&MODELS)),
    setting(
        ("ai-commit", "commit.prompt"),
        Section::Commit,
        msg("Prompt"),
        msg("The diff and recent subjects are added after it"),
        Kind::Multiline,
    ),
];

#[cfg(test)]
mod tests {
    use super::{ALLOW, PARTS, REQUIRES, SETTINGS, change, values};
    use crate::model::plugins;
    use crate::system::config::Config;

    #[test]
    fn every_row_is_in_a_part_of_its_page_and_parts_stay_together() {
        let mut order: Vec<_> =
            SETTINGS.iter().filter(|one| one.section.has_rows()).map(super::Setting::part).collect();
        for one in SETTINGS.iter().filter(|one| one.section.has_rows()) {
            assert!(PARTS.iter().any(|part| part.id == one.part() && part.page == one.section.page()), "{}", one.key);
        }
        order.dedup();
        assert_eq!(order, PARTS.map(|one| one.id));
    }

    #[test]
    fn every_setting_is_readable_and_checked() {
        let config = Config::default();
        for setting in SETTINGS {
            values(&config, setting.key);
            assert!(change(setting.key, None).is_ok(), "{}", setting.key);
            assert!(plugins::exists(setting.plugin), "{}", setting.key);
        }
        let cases = [
            ("claude.permission_mode", vec!["yolo"], "can only be"),
            ("claude.model", vec!["a", "b"], "exactly one"),
            ("open.files.a.b", vec!["x"], "letters"),
            ("nope", vec!["x"], "No such setting"),
            ("plugins.tags.todo", vec!["x"], "No such setting"),
            ("plugins.disabled", vec!["agent"], "cannot be removed"),
            (ALLOW, vec!["send", "heavy run"], "heavy run"),
            (REQUIRES, vec!["approval", "luck"], "luck"),
        ];
        for (key, given, reason) in cases {
            let given = given.into_iter().map(str::to_owned).collect();
            let error = change(key, Some(given)).unwrap_err();
            assert!(error.contains(reason), "{key}: {error}");
        }
    }
}
