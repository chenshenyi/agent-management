//! 一份假資料的位置。受測程式的四個 XDG 資料夾都指到這裡，不碰使用者的資料。

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const BENCH_DIR: &str = "agent-management-bench";

#[derive(Debug, Clone)]
pub struct Sandbox {
    pub root: PathBuf,
}

impl Sandbox {
    /// `${XDG_CACHE_HOME:-~/.cache}/agent-management-bench/<name>`：假資料刪掉可以重新產生，放 cache
    pub fn locate(name: &str) -> Result<Self, String> {
        if name.is_empty() || !name.chars().all(|one| one.is_ascii_alphanumeric() || one == '-') {
            return Err(format!("名稱只能是英數字與 -：{name}"));
        }
        let cache = env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
        let cache = match cache {
            Some(cache) => cache,
            None => PathBuf::from(env::var_os("HOME").ok_or("沒有設定 HOME")?).join(".cache"),
        };
        Ok(Self { root: cache.join(BENCH_DIR).join(name) })
    }

    /// 匯入受測程式的假資料夾
    pub fn tree(&self) -> PathBuf {
        self.root.join("tree")
    }

    pub fn data(&self) -> PathBuf {
        self.root.join("data").join("agent-management")
    }

    /// 在這份假資料上執行受測程式
    pub fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        for (variable, folder) in [
            ("XDG_DATA_HOME", "data"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
            ("CLAUDE_CONFIG_DIR", "claude"),
        ] {
            command.env(variable, self.root.join(folder));
        }
        command
    }
}
