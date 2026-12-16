//! 電腦上的位置（XDG）與子行程要用的 PATH。

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::problem::{Outcome, Problem};

const APP_DIR: &str = "agent-management";
/// 從 Finder 打開 .app 時拿到的 PATH，裡面找不到使用者安裝的工具
const LAUNCHD_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const PATH_MARKER: &str = "__AGENT_MANAGEMENT_PATH__";

#[derive(Debug, Clone)]
pub struct Local {
    pub home: PathBuf,
    data_home: PathBuf,
    config_home: PathBuf,
}

impl Local {
    pub fn from_environment() -> Outcome<Self> {
        let home = env::var_os("HOME").map(PathBuf::from).ok_or_else(|| Problem::Fatal("沒有設定 HOME".to_owned()))?;
        let xdg = |name: &str, fallback: &str| {
            env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
        };
        let data_home = xdg("XDG_DATA_HOME", ".local/share");
        let config_home = xdg("XDG_CONFIG_HOME", ".config");
        Ok(Self { home, data_home, config_home })
    }

    pub fn sessions(&self) -> PathBuf {
        self.data_home.join(APP_DIR).join("sessions")
    }

    pub fn workspace_file(&self) -> PathBuf {
        self.data_home.join(APP_DIR).join("workspace.json")
    }

    /// 新 worktree 的預設位置：照 repo 相對家目錄的路徑分層，同名的 repo 不會撞在一起
    pub fn worktree_directory(&self, repository: &Path) -> PathBuf {
        let relative =
            repository.strip_prefix(&self.home).or_else(|_| repository.strip_prefix("/")).unwrap_or(repository);
        self.data_home.join(APP_DIR).join("worktrees").join(relative)
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_home.join(APP_DIR).join("config.toml")
    }

    /// 在另一個終端機重新執行本程式時要帶過去的環境變數
    pub fn environment(&self) -> [(&'static str, &Path); 2] {
        [("XDG_DATA_HOME", &self.data_home), ("XDG_CONFIG_HOME", &self.config_home)]
    }
}

/// 建立外部指令。PATH 是 Finder 給的最小值時換成使用者登入 shell 的，git 的 filter（LFS）與 claude 才找得到工具
pub fn command(program: impl AsRef<OsStr>) -> Command {
    static LOGIN_PATH: OnceLock<Option<String>> = OnceLock::new();
    let mut command = Command::new(program);
    if let Some(path) = LOGIN_PATH.get_or_init(login_path) {
        command.env("PATH", path);
    }
    command
}

fn login_path() -> Option<String> {
    if env::var("PATH").is_ok_and(|path| path != LAUNCHD_PATH) {
        return None;
    }
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
    let script = format!("printf '\\n{PATH_MARKER}%s\\n' \"$PATH\"");
    let output = Command::new(shell).args(["-lic", &script]).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().find_map(|line| line.strip_prefix(PATH_MARKER)).map(str::to_owned)
}
