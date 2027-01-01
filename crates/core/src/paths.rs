//! 電腦上的位置（XDG）與子行程要用的 PATH。

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, Metadata, Permissions};
use std::os::unix::fs::PermissionsExt as _;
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

    /// 四個位置裡本程式自己的那一層只給使用者自己讀：裡面有對話與程式碼，系統的預設同一台電腦的其他帳號也讀得到。
    /// 還沒建立的、是符號連結的（使用者自己的安排）不動；改不了也不影響使用
    pub fn protect(&self) {
        for folder in [&self.data_home, &self.config_home, &self.state_home, &self.cache_home] {
            let folder = folder.join(APP_DIR);
            let open = |found: Metadata| found.is_dir() && found.permissions().mode() & 0o077 != 0;
            if fs::symlink_metadata(&folder).is_ok_and(open) {
                fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap_or_default();
            }
        }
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

    /// 網站給的答案（MR、issue、pipeline…）
    #[must_use]
    pub fn forge_cache(&self) -> PathBuf {
        self.cache().join("forge")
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

    /// 側欄上開著的網頁
    #[must_use]
    pub fn pages_file(&self) -> PathBuf {
        self.data().join("pages.json")
    }

    /// 側欄上開著的終端機
    #[must_use]
    pub fn terminals_file(&self) -> PathBuf {
        self.data().join("terminals.json")
    }

    /// 正在 review 哪些 MR；隨時可以重新打開，所以在 state
    #[must_use]
    pub fn reviews_file(&self) -> PathBuf {
        self.state().join("reviews.json")
    }

    /// 哪個 session 在盯哪個 MR
    #[must_use]
    pub fn watches_file(&self) -> PathBuf {
        self.state().join("watches.json")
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
    pub fn listing(&self) -> [(&'static str, PathBuf); 16] {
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
            ("pages_file", self.pages_file()),
            ("terminals_file", self.terminals_file()),
            ("reviews_file", self.reviews_file()),
            ("watches_file", self.watches_file()),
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

/// 執行檔在哪個 `.app` 裡
#[must_use]
pub fn application(program: &Path) -> Option<PathBuf> {
    let found = program.ancestors().find(|one| one.extension().is_some_and(|extension| extension == "app"));
    found.map(Path::to_path_buf)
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

/// 從 Finder 開的：環境裡沒有使用者在 shell 設定裡寫的東西
fn from_finder() -> bool {
    env::var("PATH").is_ok_and(|path| path == LAUNCHD_PATH)
}

fn login_path() -> Option<String> {
    if !from_finder() && env::var_os("PATH").is_some() {
        return None;
    }
    login_variables(&login_shell(), &["PATH"]).remove("PATH")
}

/// 使用者設的環境變數裡 `names` 這幾個；從 Finder 打開時問登入 shell。只問指名的，不把整個環境（可能有密鑰）讀進來
#[must_use]
pub fn variables(names: &[&str]) -> BTreeMap<String, String> {
    let own = || names.iter().filter_map(|name| Some(((*name).to_owned(), env::var(name).ok()?)));
    let mut found = if from_finder() { login_variables(&login_shell(), names) } else { BTreeMap::new() };
    found.extend(own());
    found
}

fn login_shell() -> String {
    env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned())
}

/// 問登入 shell；`names` 是程式裡寫死的名稱，直接放進指令。沒設的不在結果裡
fn login_variables(shell: &str, names: &[&str]) -> BTreeMap<String, String> {
    let print = |name: &&str| format!("printf '\\n{PATH_MARKER}%s=%s\\n' {name} \"${name}\"");
    let script = names.iter().map(print).collect::<Vec<_>>().join("; ");
    let Ok(output) = Command::new(shell).args(["-lic", &script]).stdin(Stdio::null()).output() else {
        return BTreeMap::new();
    };
    read_variables(&String::from_utf8_lossy(&output.stdout))
}

/// 登入時印的其他東西略過
fn read_variables(text: &str) -> BTreeMap<String, String> {
    let marked = text.lines().filter_map(|line| line.strip_prefix(PATH_MARKER)?.split_once('='));
    marked.filter(|(_, value)| !value.is_empty()).map(|(name, value)| (name.to_owned(), value.to_owned())).collect()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::{Local, PATH_MARKER, login_variables, read_variables};

    #[test]
    fn a_login_shell_is_asked_for_named_variables_only() {
        let text = format!("welcome\n{PATH_MARKER}A=/x=y\nB=/no\n{PATH_MARKER}C=\n");
        let found = read_variables(&text);
        assert_eq!(found.into_iter().collect::<Vec<_>>(), [("A".to_owned(), "/x=y".to_owned())]);
        // 真的 shell 也照這個寫法回答；不用使用者的，他的設定可能很慢
        let asked = login_variables("/bin/sh", &["HOME", "NOT_SET_BY_ANYONE_HERE"]);
        assert!(asked.len() == 1 && asked["HOME"].starts_with('/'), "{asked:?}");
    }

    #[test]
    fn only_the_folders_of_this_app_are_closed_to_others() {
        let root = tempfile::tempdir().unwrap();
        let local = Local::at(root.path());
        let elsewhere = root.path().join("dotfiles");
        for folder in [&local.data().join("sessions"), &elsewhere, &root.path().join("config")] {
            fs::create_dir_all(folder).unwrap();
        }
        let config = root.path().join("config/agent-management");
        symlink(&elsewhere, &config).unwrap();
        for folder in [&local.data(), &local.data().join("sessions"), &elsewhere] {
            fs::set_permissions(folder, Permissions::from_mode(0o755)).unwrap();
        }
        local.protect();
        let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(local.data()), 0o700);
        for untouched in [local.data().join("sessions"), elsewhere] {
            assert_eq!(mode(untouched), 0o755);
        }
        assert!(!local.state().exists());
    }
}
