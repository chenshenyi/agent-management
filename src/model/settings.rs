//! 可以改的設定。視窗的設定頁與命令列的 `config` 都照這張表。

use std::iter;

use super::plugins;
use crate::system::config::{Change, Config};
use am_core::locale::{Msg, fixed, msg, tr};
use am_core::trf;
use am_market::external;

/// Claude Code `--permission-mode` 接受的值
pub const PERMISSION_MODES: [&str; 6] = ["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"];
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const WHEN_DENIED: [&str; 3] = ["ask", "terminal", "notice"];
const ON_LIMIT: [&str; 2] = ["resume", "notice"];
const ENTRYPOINTS: [&str; 2] = ["default", "agent-management"];
const MODELS: [&str; 4] = ["haiku", "sonnet", "opus", "fable"];
/// 各副檔名用的 App：`open.files.<副檔名>`
pub const FILES_PREFIX: &str = "open.files.";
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

/// 設定頁的一組分頁（右側欄列出來的）：代號與名稱
#[derive(Debug, Clone, Copy)]
pub struct Group {
    pub id: &'static str,
    pub title: Msg,
    /// 底下的分頁；標題打開第一頁。空的是標題自己就是一頁
    pub pages: &'static [(&'static str, Msg)],
}

const fn group(id: &'static str, title: Msg, pages: &'static [(&'static str, Msg)]) -> Group {
    Group { id, title, pages }
}

pub const GROUPS: [Group; 6] = [
    group(
        "agent",
        fixed("Agent"),
        &[("run", msg("Background runs")), ("allowed", msg("Allowed actions")), ("commit", msg("Commit messages"))],
    ),
    group("opening", msg("Open with"), &[("terminal", msg("Terminal")), ("open", msg("Folders and files"))]),
    group("workspaces", fixed("Workspaces"), &[("roots", msg("Imported folders")), ("worktree", fixed("Worktree"))]),
    group(
        PLUGIN_GROUP,
        fixed("Extensions"),
        &[
            ("core", msg("Core extensions")),
            ("hosting", msg("Git hosting")),
            ("highlight", msg("Syntax highlighting")),
            ("theme", msg("Themes")),
            ("locale", msg("Languages")),
            ("market", msg("Marketplaces")),
        ],
    ),
    group(SHORTCUTS, msg("Keyboard shortcuts"), &[]),
    group("about", msg("About"), &[]),
];

pub const PLUGIN_GROUP: &str = "plugins";
pub const SHORTCUTS: &str = "shortcuts";

/// 只在全域看得到的分頁；群組是底下全部都只在全域
pub fn is_global(page: &str) -> bool {
    GROUPS.iter().find(|group| group.id == page).map_or_else(
        || {
            matches!(page, "roots" | "allowed")
                || GROUPS.iter().any(|group| group.id == PLUGIN_GROUP && holds(group, page))
        },
        |group| group.id == PLUGIN_GROUP || group.pages.iter().all(|(id, _)| is_global(id)),
    )
}

fn holds(group: &Group, page: &str) -> bool {
    group.pages.iter().any(|(id, _)| *id == page)
}

/// 全部分頁與群組的代號
pub fn page_ids() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().flat_map(|group| iter::once(group.id).chain(group.pages.iter().map(|(id, _)| *id)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Terminal,
    Run,
    Open,
    Commit,
    Worktree,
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

pub const SETTINGS: [Setting; 20] = [
    setting(
        ("open-with", "terminal.app"),
        Section::Terminal,
        msg("Terminal app"),
        msg("Anything other than “Terminal” has not been tested"),
        Kind::App,
    ),
    setting(
        ("open-with", "terminal.command"),
        Section::Terminal,
        msg("Custom command"),
        msg(
            "One argument per line, not run through a shell; it has to contain {script}. Replaces the app above when set",
        ),
        Kind::List,
    ),
    setting(
        ("agent", "claude.model"),
        Section::Run,
        msg("Model"),
        msg("Follows Claude Code's own settings when empty"),
        Kind::Text,
    ),
    setting(
        ("agent", "claude.effort"),
        Section::Run,
        fixed("Effort"),
        msg("How hard to think; follows Claude Code's own settings when empty"),
        Kind::Suggestions(&EFFORTS),
    ),
    setting(
        ("agent", "claude.permission_mode"),
        Section::Run,
        msg("Permission mode for background runs"),
        msg("How actions that need permission are handled is set in “When permission is needed”"),
        Kind::Choice(&PERMISSION_MODES),
    ),
    setting(
        ("agent", "claude.when_denied"),
        Section::Run,
        msg("When permission is needed"),
        msg(
            "ask: the background run waits, and you allow or deny it on the session page; terminal: opens a terminal to take over (uses one more round of quota); notice: denies it and only tells you",
        ),
        Kind::Choice(&WHEN_DENIED),
    ),
    setting(
        ("agent", "claude.on_limit"),
        Section::Run,
        msg("When the quota runs out"),
        msg("resume: continues by itself once the quota resets (press Stop to cancel); notice: stops"),
        Kind::Choice(&ON_LIMIT),
    ),
    setting(("agent", "claude.program"), Section::Run, msg("claude executable"), msg("A name or a path"), Kind::Text),
    setting(
        ("agent", "claude.entrypoint"),
        Section::Run,
        msg("Reported client"),
        msg(
            "default: claude -p keeps reporting sdk-cli, which some report uses up the 5-hour quota faster. agent-management: reports this app's name instead; this is undocumented, and Anthropic has not commented on it",
        ),
        Kind::Choice(&ENTRYPOINTS),
    ),
    setting(
        ("agent", "claude.extra_args"),
        Section::Run,
        msg("Extra arguments"),
        msg("One per line, added every time claude starts. For example --allowedTools and Bash(cargo *) on two lines"),
        Kind::List,
    ),
    setting(
        ("open-with", "open.folder"),
        Section::Open,
        msg("Folders"),
        msg("The app used by “Open folder” in the Files tab of the right sidebar"),
        Kind::App,
    ),
    setting(
        ("open-with", "open.text"),
        Section::Open,
        msg("Plain text files"),
        msg("Opens plain text files when no app is set for the extension; follows the system default when empty"),
        Kind::App,
    ),
    setting(("open-with", "open.diff"), Section::Open, fixed("Diff"), msg("For a viewer to come"), Kind::App),
    setting(
        ("workspaces", "worktree.copy"),
        Section::Worktree,
        msg("Files to copy"),
        msg(
            "One path per line, relative to the repo, for example .env. Copied from the repo into each new worktree; files that are already there stay as they are",
        ),
        Kind::List,
    ),
    setting(
        ("workspaces", "worktree.share"),
        Section::Worktree,
        msg("Folders to share"),
        msg(
            "One path per line, relative to the repo, for example node_modules. The worktree gets a symbolic link, so changes in one place show up in all of them",
        ),
        Kind::List,
    ),
    setting(
        ("workspaces", "worktree.command"),
        Section::Worktree,
        msg("Command to run"),
        msg("Runs in the background in each new worktree with your shell, for example npm install"),
        Kind::Multiline,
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
    setting(
        ("ai-commit", "commit.model"),
        Section::Commit,
        msg("Model"),
        msg("The model that writes commit messages"),
        Kind::Suggestions(&MODELS),
    ),
    setting(
        ("ai-commit", "commit.prompt"),
        Section::Commit,
        msg("Prompt"),
        msg("What you ask of the message; the diff and recent subjects are added after it"),
        Kind::Multiline,
    ),
];

/// 一頁裡的一個小節；`title` 是 `None` 的那一頁不分
#[derive(Debug, Clone, Copy)]
pub struct Part {
    pub id: &'static str,
    pub page: &'static str,
    pub title: Option<Msg>,
}

const fn part(id: &'static str, page: &'static str, title: Option<Msg>) -> Part {
    Part { id, page, title }
}

/// 照這個順序由上往下排；`SETTINGS` 裡同一個小節的要放在一起
pub const PARTS: [Part; 8] = [
    part("terminal", "terminal", None),
    part("model", "run", Some(msg("Model"))),
    part("permission", "run", Some(msg("Permissions"))),
    part("limit", "run", Some(msg("When the quota runs out"))),
    part("advanced", "run", Some(msg("Advanced"))),
    part("open", "open", None),
    part("worktree", "worktree", Some(msg("New worktrees"))),
    part("commit", "commit", None),
];

impl Setting {
    /// 在哪個小節（[`PARTS`] 的代號）
    pub fn part(&self) -> &'static str {
        match self.key {
            "claude.model" | "claude.effort" => "model",
            "claude.permission_mode" | "claude.when_denied" => "permission",
            "claude.on_limit" => "limit",
            _ if self.section == Section::Run => "advanced",
            _ => self.section.page(),
        }
    }
}

/// 目前的值；沒有值是空清單
pub fn values(config: &Config, key: &str) -> Vec<String> {
    let one = |text: &str| if text.is_empty() { Vec::new() } else { vec![text.to_owned()] };
    match key {
        "terminal.app" => one(&config.terminal.app),
        "terminal.command" => config.terminal.command.clone(),
        "claude.program" => one(&config.claude.program),
        "claude.model" => one(config.claude.model.as_deref().unwrap_or_default()),
        "claude.effort" => one(&config.claude.effort),
        "claude.permission_mode" => one(&config.claude.permission_mode),
        "claude.when_denied" => one(&config.claude.when_denied),
        "claude.on_limit" => one(&config.claude.on_limit),
        "claude.entrypoint" => one(&config.claude.entrypoint),
        "claude.extra_args" => config.claude.extra_args.clone(),
        "open.folder" => one(&config.open.folder),
        "open.text" => one(&config.open.text),
        "open.diff" => one(&config.open.diff),
        "worktree.copy" => config.worktree.copy.clone(),
        "worktree.share" => config.worktree.share.clone(),
        "worktree.command" => one(&config.worktree.command),
        "commit.model" => one(&config.commit.model),
        "commit.prompt" => one(config.commit.prompt()),
        "appearance.theme" => one(&config.appearance.theme),
        "appearance.language" => one(&config.appearance.language),
        DISABLED => config.plugins.disabled.clone(),
        _ => {
            if let Some(name) = key.strip_prefix(LOCALES_PREFIX) {
                return config.plugins.locales.get(name).map_or_default(|code| one(code));
            }
            let extension = key.strip_prefix(FILES_PREFIX).unwrap_or_default();
            config.open.files.get(extension).map_or_default(|app| one(app))
        }
    }
}

fn kind_of(key: &str) -> Result<Kind, String> {
    if key == DISABLED {
        return Ok(Kind::List);
    }
    if key.strip_prefix(LOCALES_PREFIX).is_some_and(external::valid_name) {
        return Ok(Kind::Text);
    }
    if let Some(extension) = key.strip_prefix(FILES_PREFIX) {
        let valid = !extension.is_empty() && extension.chars().all(|one| one.is_ascii_alphanumeric());
        return if valid {
            Ok(Kind::App)
        } else {
            Err(trf!("An extension can only use letters and digits: {extension}", extension))
        };
    }
    let found = SETTINGS.iter().find(|one| one.key == key);
    found.map(|one| one.kind).ok_or_else(|| trf!("No such setting: {key} (`config list` shows all of them)", key))
}

/// 檢查鍵與值。`values` 是 `None` 代表回到預設
pub fn change(key: &str, values: Option<Vec<String>>) -> Result<Change, String> {
    let kind = kind_of(key)?;
    if let Some(given) = &values {
        match (kind, given.as_slice()) {
            (Kind::List, _) | (Kind::Text | Kind::App | Kind::Multiline | Kind::Suggestions(_), [_]) => {}
            (Kind::Choice(choices), [value]) if choices.contains(&value.as_str()) => {}
            (Kind::Choice(choices), _) => {
                return Err(trf!("{key} can only be: {choices}", key, choices = choices.join(tr(", "))));
            }
            (Kind::Text | Kind::App | Kind::Multiline | Kind::Suggestions(_), _) => {
                return Err(trf!("{key} takes exactly one value", key));
            }
        }
    }
    if key == DISABLED
        // 內建的只有選用功能能停；其他名稱是外部 plugin 的
        && let Some(bad) = values
            .iter()
            .flatten()
            .find(|id| (plugins::exists(id) && !plugins::removable(id)) || !external::valid_name(id))
    {
        return Err(trf!("This extension cannot be removed or does not exist: {bad}", bad));
    }
    Ok(Change { key: key.to_owned(), values, list: kind == Kind::List })
}

#[cfg(test)]
mod tests {
    use super::{PARTS, SETTINGS, change, values};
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
        ];
        for (key, given, reason) in cases {
            let given = given.into_iter().map(str::to_owned).collect();
            let error = change(key, Some(given)).unwrap_err();
            assert!(error.contains(reason), "{key}: {error}");
        }
    }
}
