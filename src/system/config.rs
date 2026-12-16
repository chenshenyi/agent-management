//! 使用者設定檔 `config.toml`；沒有檔案時全部用預設值，不認得的鍵視為錯誤。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use toml_edit::{Array, DocumentMut, Item, Table, TomlError, value};

use super::problem::{Outcome, Problem};

/// `terminal.command` 裡代表啟動腳本路徑的字樣
pub const SCRIPT_PLACEHOLDER: &str = "{script}";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub terminal: Terminal,
    pub claude: Claude,
    pub open: OpenWith,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OpenWith {
    /// 開資料夾用的 App
    pub folder: String,
    /// 看 diff 用的 App；空的是未設定
    pub diff: String,
    /// 副檔名（不含點）→ App
    pub files: BTreeMap<String, String>,
}

impl Default for OpenWith {
    fn default() -> Self {
        Self { folder: "Finder".to_owned(), diff: String::new(), files: BTreeMap::new() }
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
            extra_args: Vec::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Outcome<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| Problem::io("解析", path, &error)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(Problem::io("讀取", path, &error)),
        }
    }
}

/// 把視窗能改的部分寫回設定檔，其他鍵與註解保留
pub fn save(path: &Path, terminal: &Terminal, open: &OpenWith) -> Outcome {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Problem::io("讀取", path, &error)),
    };
    let updated = edit(&text, terminal, open).map_err(|error| Problem::io("解析", path, &error))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io("建立", parent, &error))?;
    }
    fs::write(path, updated).map_err(|error| Problem::io("寫入", path, &error))
}

fn edit(text: &str, terminal: &Terminal, open: &OpenWith) -> Result<String, String> {
    let mut document: DocumentMut = text.parse().map_err(|error: TomlError| error.to_string())?;
    let section = table(document.as_table_mut(), "terminal")?;
    section.insert("app", value(terminal.app.as_str()));
    if terminal.command.is_empty() {
        section.remove("command");
    } else {
        section.insert("command", value(terminal.command.iter().collect::<Array>()));
    }
    let opening = table(document.as_table_mut(), "open")?;
    opening.insert("folder", value(open.folder.as_str()));
    opening.insert("diff", value(open.diff.as_str()));
    let mut files = Table::new();
    for (extension, app) in &open.files {
        files.insert(extension, value(app.as_str()));
    }
    opening.insert("files", Item::Table(files));
    Ok(document.to_string())
}

fn table<'parent>(parent: &'parent mut Table, name: &str) -> Result<&'parent mut Table, String> {
    let item = parent.entry(name).or_insert_with(|| Item::Table(Table::new()));
    item.as_table_mut().ok_or_else(|| format!("{name} 不是 [{name}] 區段，請手動修改"))
}

#[cfg(test)]
mod tests {
    use super::{Config, OpenWith, Terminal, edit};

    #[test]
    fn partial_file_keeps_other_defaults() {
        let config: Config = toml::from_str("[claude]\nmodel = \"opus\"\n").unwrap();
        assert_eq!(config.claude.model.as_deref(), Some("opus"));
        assert_eq!(config.claude.permission_mode, "acceptEdits");
        assert_eq!(config.terminal, Config::default().terminal);
    }

    #[test]
    fn saving_keeps_comments_and_other_keys() {
        let before = "# 我的設定\n[claude]\nmodel = \"opus\" # 常用\n";
        let terminal = Terminal { app: "iTerm".to_owned(), ..Terminal::default() };
        let after = edit(before, &terminal, &OpenWith::default()).unwrap();
        assert!(after.contains("# 我的設定") && after.contains("# 常用"), "{after}");
        let parsed: Config = toml::from_str(&after).unwrap();
        assert_eq!((parsed.terminal.app.as_str(), parsed.claude.model.as_deref()), ("iTerm", Some("opus")));
    }

    #[test]
    fn unknown_key_is_rejected() {
        let result: Result<Config, _> = toml::from_str("[claude]\nmodle = \"opus\"\n");
        assert!(result.unwrap_err().to_string().contains("modle"));
    }
}
