//! 電腦上的位置（XDG）與子行程要用的 PATH。

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::problem::{Outcome, Problem};
use crate::locale::tr;

const APP_DIR: &str = "agent-management";
/// 從 Finder 打開 .app 時拿到的 PATH，裡面找不到使用者安裝的工具
const LAUNCHD_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const PATH_MARKER: &str = "__AGENT_MANAGEMENT_PATH__";

#[derive(Debug, Clone)]
pub struct Local {
    pub home: PathBuf,
    data_home: PathBuf,
    config_home: PathBuf,
    state_home: PathBuf,
    cache_home: PathBuf,
}

impl Local {
    /// 測試用：家目錄與四個 XDG 位置都在 `root` 底下
    #[must_use]
    pub fn at(root: &Path) -> Self {
        let [home, data_home, config_home, state_home, cache_home] =
            ["home", "data", "config", "state", "cache"].map(|name| root.join(name));
        Self { home, data_home, config_home, state_home, cache_home }
    }

    /// 讀環境變數決定各個位置。
    ///
    /// # Errors
    ///
    /// 沒有設定 `HOME`。
    pub fn from_environment() -> Outcome<Self> {
        let home =
            env::var_os("HOME").map(PathBuf::from).ok_or_else(|| Problem::Fatal(tr("HOME is not set").to_owned()))?;
        let xdg = |name: &str, fallback: &str| {
            env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
        };
        let data_home = xdg("XDG_DATA_HOME", ".local/share");
        let config_home = xdg("XDG_CONFIG_HOME", ".config");
        let state_home = xdg("XDG_STATE_HOME", ".local/state");
        let cache_home = xdg("XDG_CACHE_HOME", ".cache");
        Ok(Self { home, data_home, config_home, state_home, cache_home })
    }

    #[must_use]
    pub fn data(&self) -> PathBuf {
        self.data_home.join(APP_DIR)
    }

    /// 重開後要留著、但不值得備份的：執行記錄、鎖
    #[must_use]
    pub fn state(&self) -> PathBuf {
        self.state_home.join(APP_DIR)
    }

    /// 刪掉也沒關係，下次啟動重新產生的
    #[must_use]
    pub fn cache(&self) -> PathBuf {
        self.cache_home.join(APP_DIR)
    }

    #[must_use]
    pub fn workspace_file(&self) -> PathBuf {
        self.data().join("workspace.json")
    }

    #[must_use]
    pub fn todos_file(&self) -> PathBuf {
        self.data().join("todos.json")
    }

    #[must_use]
    pub fn quick_file(&self) -> PathBuf {
        self.data().join("quick.json")
    }

    #[must_use]
    pub fn approvals_file(&self) -> PathBuf {
        self.data().join("approvals.json")
    }

    #[must_use]
    pub fn remarks_file(&self) -> PathBuf {
        self.data().join("comments.json")
    }

    /// 哪個 worktree 用哪台模擬器；重新指定就好，所以在 state
    #[must_use]
    pub fn devices_file(&self) -> PathBuf {
        self.state().join("devices.json")
    }

    #[must_use]
    pub fn bookmarks_file(&self) -> PathBuf {
        self.data().join("bookmarks.json")
    }

    /// 正在 review 哪些 MR；隨時可以重新打開，所以在 state
    #[must_use]
    pub fn reviews_file(&self) -> PathBuf {
        self.state().join("reviews.json")
    }

    /// 新 worktree 的預設位置：照 repo 相對家目錄的路徑分層，同名的 repo 不會撞在一起
    #[must_use]
    pub fn worktree_directory(&self, repository: &Path) -> PathBuf {
        let relative =
            repository.strip_prefix(&self.home).or_else(|_| repository.strip_prefix("/")).unwrap_or(repository);
        self.data_home.join(APP_DIR).join("worktrees").join(relative)
    }

    #[must_use]
    pub fn config_file(&self) -> PathBuf {
        self.config_home.join(APP_DIR).join("config.toml")
    }

    /// 本程式在各 XDG 位置的資料夾，給 `paths` 列出
    #[must_use]
    pub fn listing(&self) -> [(&'static str, PathBuf); 13] {
        [
            ("config_file", self.config_file()),
            ("data", self.data()),
            ("state", self.state()),
            ("cache", self.cache()),
            ("workspace_file", self.workspace_file()),
            ("todos_file", self.todos_file()),
            ("quick_file", self.quick_file()),
            ("approvals_file", self.approvals_file()),
            ("comments_file", self.remarks_file()),
            ("bookmarks_file", self.bookmarks_file()),
            ("reviews_file", self.reviews_file()),
            ("devices_file", self.devices_file()),
            ("worktrees", self.data().join("worktrees")),
        ]
    }

    /// 在另一個終端機重新執行本程式時要帶過去的環境變數
    #[must_use]
    pub fn environment(&self) -> [(&'static str, &Path); 4] {
        [
            ("XDG_DATA_HOME", &self.data_home),
            ("XDG_CONFIG_HOME", &self.config_home),
            ("XDG_STATE_HOME", &self.state_home),
            ("XDG_CACHE_HOME", &self.cache_home),
        ]
    }
}

/// 外部指令（[`command`]）找得到的 `program`
#[must_use]
pub fn find(program: &str) -> Option<PathBuf> {
    let made = command(program);
    let set = made.get_envs().find(|(name, _)| *name == "PATH").and_then(|(_, value)| value);
    let path = set.map(OsStr::to_os_string).or_else(|| env::var_os("PATH"))?;
    env::split_paths(&path).map(|directory| directory.join(program)).find(|one| one.is_file())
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
