//! 使用者設定檔 `config.toml`；沒有檔案時全部用預設值，不認得的鍵視為錯誤。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use toml_edit::{Array, DocumentMut, Item, Table, TomlError, value};

use am_core::problem::{Outcome, Problem};

/// `terminal.command` 裡代表啟動腳本路徑的字樣
pub const SCRIPT_PLACEHOLDER: &str = "{script}";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub terminal: Terminal,
    pub claude: Claude,
    pub open: OpenWith,
    pub commit: CommitMessage,
    pub plugins: Plugins,
    /// 以前可以指定 worktree 放哪裡；現在不看，舊設定檔還有這一段時不能因此整份讀不進來
    pub worktree: BTreeMap<String, String>,
    pub appearance: Appearance,
}

/// 外觀
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// 主題的名稱：`default`（預設）或裝好的主題 plugin；空的是預設
    pub theme: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plugins {
    /// 以前可以改 plugin 的 tag；現在不看，舊設定檔還有這一段時不能因此整份讀不進來
    pub tags: BTreeMap<String, Vec<String>>,
    /// 移除（停用）的 plugin
    pub disabled: Vec<String>,
}

/// 用 AI 產生 commit message
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CommitMessage {
    pub model: String,
    /// 系統提示詞；diff 從 stdin 給
    pub prompt: String,
}

impl Default for CommitMessage {
    fn default() -> Self {
        Self { model: "haiku".to_owned(), prompt: PROMPT.to_owned() }
    }
}

const PROMPT: &str = "依照使用者給的 diff 寫一則 git commit message。\n\
第一行是摘要（50 字以內），空一行後條列改了什麼、為什麼。\n\
語言與寫法跟著最近的 commit 標題；沒有的話用繁體中文。\n\
只輸出訊息本身，不要說明文字，不要 code block。";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OpenWith {
    /// 開資料夾用的 App
    pub folder: String,
    /// 開純文字檔的 App（沒有指定副檔名的 App 時用）；空的是照系統預設
    pub text: String,
    /// 看 diff 用的 App；空的是未設定
    pub diff: String,
    /// 副檔名（不含點）→ App
    pub files: BTreeMap<String, String>,
}

impl Default for OpenWith {
    fn default() -> Self {
        Self { folder: "Finder".to_owned(), text: "TextEdit".to_owned(), diff: String::new(), files: BTreeMap::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terminal {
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
#[serde(default, deny_unknown_fields)]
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
        Self { app: "Terminal".to_owned(), command: Vec::new() }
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
    /// 這個 plugin 沒有被使用者移除。它依賴的有沒有在用另外看 `model::plugins::enabled`
    pub fn enabled(&self, id: &str) -> bool {
        !self.plugins.disabled.iter().any(|one| one == id)
    }

    pub fn load(path: &Path) -> Outcome<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| Problem::io("解析", path, &error)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(Problem::io("讀取", path, &error)),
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

/// 把改動寫回設定檔，其他鍵與註解保留；改完讀不懂就不寫
pub fn apply(path: &Path, changes: &[Change]) -> Outcome {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Problem::io("讀取", path, &error)),
    };
    let updated = edit(&text, changes).map_err(|error| Problem::io("修改", path, &error))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io("建立", parent, &error))?;
    }
    fs::write(path, updated).map_err(|error| Problem::io("寫入", path, &error))
}

fn edit(text: &str, changes: &[Change]) -> Result<String, String> {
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
                        *old = new.into_value().map_err(|_item| format!("{name} 寫不進去"))?;
                        *old.decor_mut() = decor;
                    }
                    None => drop(section.insert(name, new)),
                }
            }
        }
    }
    let updated = document.to_string();
    let config: Config = toml::from_str(&updated).map_err(|error| error.to_string())?;
    let command = &config.terminal.command;
    if !command.is_empty() && !command.iter().any(|part| part.contains(SCRIPT_PLACEHOLDER)) {
        return Err(format!("terminal.command 要包含 {SCRIPT_PLACEHOLDER}"));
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
    item.as_table_mut().ok_or_else(|| format!("{name} 不是 [{name}] 區段，請手動修改"))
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
    fn unknown_key_is_rejected() {
        let result: Result<Config, _> = toml::from_str("[claude]\nmodle = \"opus\"\n");
        assert!(result.unwrap_err().to_string().contains("modle"));
    }
}
