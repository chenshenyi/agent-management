//! 使用者設定檔 `config.toml`；沒有檔案時全部用預設值。
//! 不認得的鍵略過（可能是別的版本寫的，列出來見 `model::layers`），認得但值不對的是錯誤。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use toml_edit::{Array, DocumentMut, Item, Table, TomlError, value};

use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// `terminal.command` 裡代表啟動腳本路徑的字樣
pub const SCRIPT_PLACEHOLDER: &str = "{script}";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub terminal: Terminal,
    pub claude: Claude,
    pub agents: Agents,
    pub open: OpenWith,
    pub commit: CommitMessage,
    pub plugins: Plugins,
    pub worktree: WorktreeSetup,
    pub appearance: Appearance,
    pub merge: Merge,
    pub gitlab: Gitlab,
    /// 動作的代號 → 使用者選的快捷鍵；空的是不用快捷鍵（`model::shortcuts::bindings`）
    pub shortcuts: BTreeMap<String, String>,
}

/// 核可合併之前要符合什麼
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Merge {
    /// `reviewer`、`approval`、`checks`；空的是都不檢查
    pub requires: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Gitlab {
    /// 主機名稱看不出來、但是是 GitLab 的主機
    pub hosts: Vec<String>,
}

/// agent 自己呼叫本程式的指令
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// 不問就放行的（例：`send`、`worktree add`）；不認得的不算
    pub allow: Vec<String>,
}

/// 新 worktree 的準備步驟（路徑都相對 repo 根目錄），與可以標的狀態。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WorktreeSetup {
    /// 從 repo 複製過去的檔案或資料夾
    pub copy: Vec<String>,
    /// 用符號連結共用的檔案或資料夾
    pub share: Vec<String>,
    /// 在 worktree 裡執行的指令（使用者的 shell）
    pub command: String,
    /// 側欄可以標的狀態
    pub statuses: Vec<String>,
}

/// 外觀
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// 主題的名稱：`default`（預設）或裝好的主題 plugin；空的是預設
    pub theme: String,
    /// 語系 plugin 的名稱；空的或 `default` 是英文
    pub language: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Plugins {
    /// 移除（停用）的 plugin
    pub disabled: Vec<String>,
    /// 自己選語言的 plugin → 語系代號（`en` 是英文原文）；不在裡面的跟著 App
    pub locales: BTreeMap<String, String>,
}

/// 用 AI 產生 commit message
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CommitMessage {
    pub model: String,
    /// 系統提示詞；diff 從 stdin 給。空的是內建的那一段（照現在的語系），用 `prompt()` 讀
    pub prompt: String,
}

impl CommitMessage {
    pub fn prompt(&self) -> &str {
        if self.prompt.is_empty() { PROMPT.tr() } else { &self.prompt }
    }
}

impl Default for CommitMessage {
    fn default() -> Self {
        Self { model: "haiku".to_owned(), prompt: String::new() }
    }
}

const PROMPT: Msg = msg(
    "Write a git commit message for the diff the user gives you.\nThe first line is a summary (50 characters or fewer). After a blank line, list what changed and why.\nFollow the language and style of the recent commit subjects; if there are none, use English.\nOutput only the message itself: no explanation and no code block.",
);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OpenWith {
    /// 開資料夾用的 App
    pub folder: String,
    /// 開純文字檔的 App（沒有指定副檔名的 App 時用）；空的是照系統預設
    pub text: String,
    /// 副檔名（不含點）→ App
    pub files: BTreeMap<String, String>,
}

impl Default for OpenWith {
    fn default() -> Self {
        Self { folder: "Finder".to_owned(), text: "TextEdit".to_owned(), files: BTreeMap::new() }
    }
}

/// `terminal.open_in`：開在本程式的視窗裡（快速指令不看這個設定，能開在視窗裡就開在視窗裡）
pub const IN_WINDOW: &str = "window";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Terminal {
    /// `app` 或 [`IN_WINDOW`]
    pub open_in: String,
    /// 開啟腳本用的 App 名稱或路徑
    pub app: String,
    /// 自訂的指令與參數，不經 shell；不是空的時候取代 `app`，其中一個參數要包含 `{script}`
    pub command: Vec<String>,
}

impl Terminal {
    /// 開終端機要執行的指令
    pub fn argv(&self) -> Vec<String> {
        if !self.command.is_empty() {
            return self.command.clone();
        }
        let app = self.app.as_str();
        // Ghostty 不接受直接開腳本檔，要用參數帶
        let parts: &[&str] = if app.ends_with("Ghostty") || app.ends_with("Ghostty.app") {
            &["open", "-na", app, "--args", "-e", SCRIPT_PLACEHOLDER]
        } else {
            &["open", "-a", app, SCRIPT_PLACEHOLDER]
        };
        parts.iter().map(|&part| part.to_owned()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Claude {
    pub program: String,
    pub model: Option<String>,
    /// 只用在無頭執行；接手後的互動 session 照 Claude Code 自己的設定
    pub permission_mode: String,
    /// `--effort`（low、medium、high、xhigh、max）；空的照 Claude Code 自己的設定
    pub effort: String,
    /// 背景執行有動作需要確認時：`ask` 停著等使用者在本程式回答；`terminal` 被拒絕後自動開終端機接手；`notice` 只提醒
    pub when_denied: String,
    /// 額度用完時：`resume` 等重置後自動接著做，`notice` 停下來
    pub on_limit: String,
    /// 無頭執行向 Anthropic 回報的呼叫端：`default` 是 Claude Code 自己的（`sdk-cli`），`agent-management` 用本程式的名稱
    pub entrypoint: String,
    /// 每次啟動 claude 都加上的參數
    pub extra_args: Vec<String>,
}

impl Default for Terminal {
    fn default() -> Self {
        Self { open_in: "app".to_owned(), app: "Terminal".to_owned(), command: Vec::new() }
    }
}

impl Default for Claude {
    fn default() -> Self {
        Self {
            program: "claude".to_owned(),
            model: None,
            permission_mode: "acceptEdits".to_owned(),
            effort: String::new(),
            when_denied: "ask".to_owned(),
            on_limit: "notice".to_owned(),
            entrypoint: "default".to_owned(),
            extra_args: Vec::new(),
        }
    }
}

impl Config {
    /// 這個 plugin 沒有被使用者移除。要不要做它的事問 `Context::enabled`：它依賴的被移除時也不做
    pub fn kept(&self, id: &str) -> bool {
        !self.plugins.disabled.iter().any(|one| one == id)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    pub fn load(path: &Path) -> Outcome<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|error| Problem::io(tr("parse"), path, &error)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(Problem::io(tr("read"), path, &error)),
        }
    }
}

/// 一個設定的改動；`values` 是 `None` 代表拿掉那個鍵（回到預設）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// `區段.鍵`，或 `open.files.<副檔名>`
    pub key: String,
    pub values: Option<Vec<String>>,
    pub list: bool,
}

/// 把改動套進設定檔的內容，其他鍵與註解保留；改完讀不懂是錯誤。寫回檔案用 `actions::config` 的 `set` 與 `set_global`
pub fn edit(text: &str, changes: &[Change]) -> Result<String, String> {
    let mut document: DocumentMut = text.parse().map_err(|error: TomlError| error.to_string())?;
    for change in changes {
        let mut names: Vec<&str> = change.key.split('.').collect();
        let name = names.pop().unwrap_or_default();
        let mut section = document.as_table_mut();
        for part in names {
            section = table(section, part)?;
        }
        match &change.values {
            None => drop(section.remove(name)),
            Some(values) => {
                let new = if change.list {
                    value(values.iter().collect::<Array>())
                } else {
                    value(values.first().map_or("", String::as_str))
                };
                // 換值時保留那一行原有的註解
                match section.get_mut(name).and_then(Item::as_value_mut) {
                    Some(old) => {
                        let decor = old.decor().clone();
                        *old = new.into_value().map_err(|_item| trf!("Could not write {name}", name))?;
                        *old.decor_mut() = decor;
                    }
                    None => drop(section.insert(name, new)),
                }
            }
        }
    }
    let updated = document.to_string();
    let config = Config::parse(&updated)?;
    let command = &config.terminal.command;
    if !command.is_empty() && !command.iter().any(|part| part.contains(SCRIPT_PLACEHOLDER)) {
        return Err(trf!(
            "terminal.command has to contain {script_placeholder}",
            script_placeholder = SCRIPT_PLACEHOLDER
        ));
    }
    Ok(updated)
}

fn table<'parent>(parent: &'parent mut Table, name: &str) -> Result<&'parent mut Table, String> {
    // 只有子表格的上層不寫出自己的標題
    let item = parent.entry(name).or_insert_with(|| {
        let mut new = Table::new();
        new.set_implicit(true);
        Item::Table(new)
    });
    item.as_table_mut().ok_or_else(|| trf!("{name} is not a [{name}] section; please fix it by hand", name))
}

#[cfg(test)]
mod tests {
    use super::{Change, Config, edit};

    #[test]
    fn partial_file_keeps_other_defaults() {
        let config: Config = toml::from_str("[claude]\nmodel = \"opus\"\n").unwrap();
        assert_eq!(config.claude.model.as_deref(), Some("opus"));
        assert_eq!(config.claude.permission_mode, "acceptEdits");
        assert_eq!(config.terminal, Config::default().terminal);
    }

    fn change(key: &str, values: Option<&[&str]>, list: bool) -> Change {
        let values = values.map(|all| all.iter().map(|&one| one.to_owned()).collect());
        Change { key: key.to_owned(), values, list }
    }

    #[test]
    fn editing_keeps_comments_and_other_keys() {
        let before = "# 我的設定\n[claude]\nmodel = \"opus\" # 常用\n";
        let changes =
            [change("claude.model", Some(&["haiku"]), false), change("open.files.md", Some(&["Typora"]), false)];
        let after = edit(before, &changes).unwrap();
        assert!(after.contains("# 我的設定") && after.contains("\"haiku\" # 常用"), "{after}");
        let parsed: Config = toml::from_str(&after).unwrap();
        assert_eq!(parsed.open.files.get("md").map(String::as_str), Some("Typora"));
        let reset = edit(&after, &[change("claude.model", None, false)]).unwrap();
        assert!(!reset.contains("haiku"), "{reset}");
    }

    #[test]
    fn refuses_a_command_without_the_script() {
        let error = edit("", &[change("terminal.command", Some(&["kitty"]), true)]).unwrap_err();
        assert!(error.contains("{script}"), "{error}");
    }

    #[test]
    fn retired_settings_do_not_break_the_file() {
        let config: Config = toml::from_str(
            "[worktree]\nlocation = \"~/wt\"\n[plugins.tags]\ntodo = [\"x\"]\n[claude]\nmodel = \"opus\"\n",
        )
        .unwrap();
        assert_eq!(config.claude.model.as_deref(), Some("opus"));
    }

    #[test]
    fn unknown_keys_survive_editing_and_wrong_values_are_refused() {
        let before = "[claude]\nmodle = \"opus\" # 別的版本寫的\n[future]\nx = 1\n";
        let after = edit(before, &[change("claude.model", Some(&["haiku"]), false)]).unwrap();
        assert!(after.contains("modle = \"opus\" # 別的版本寫的") && after.contains("[future]\nx = 1"), "{after}");
        let error = edit("[claude]\nprogram = 5\n", &[change("claude.model", Some(&["haiku"]), false)]).unwrap_err();
        assert!(error.contains("expected a string"), "{error}");
    }
}
