//! 使用者設定檔 `config.toml`；沒有檔案時全部用預設值，不認得的鍵視為錯誤。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::problem::{Outcome, Problem};

/// `terminal.command` 裡代表啟動腳本路徑的字樣
pub const SCRIPT_PLACEHOLDER: &str = "{script}";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub terminal: Terminal,
    pub claude: Claude,
    pub worktree: Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terminal {
    /// 開終端機的指令與參數，不經 shell；其中一個參數要包含 `{script}`
    pub command: Vec<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Worktree {
    /// worktree 放哪裡；相對路徑以 repo 根目錄為準
    pub directory: PathBuf,
}

impl Default for Terminal {
    fn default() -> Self {
        Self { command: ["open", "-a", "Terminal", SCRIPT_PLACEHOLDER].map(str::to_owned).to_vec() }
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

impl Default for Worktree {
    fn default() -> Self {
        Self { directory: PathBuf::from(".claude/worktrees") }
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

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn partial_file_keeps_other_defaults() {
        let config: Config = toml::from_str("[claude]\nmodel = \"opus\"\n").unwrap();
        assert_eq!(config.claude.model.as_deref(), Some("opus"));
        assert_eq!(config.claude.permission_mode, "acceptEdits");
        assert_eq!(config.terminal, Config::default().terminal);
    }

    #[test]
    fn unknown_key_is_rejected() {
        let result: Result<Config, _> = toml::from_str("[claude]\nmodle = \"opus\"\n");
        assert!(result.unwrap_err().to_string().contains("modle"));
    }
}
