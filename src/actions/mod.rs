//! 命令列與視窗共用的動作。

pub mod commands;
pub mod config;
pub mod fileops;
pub mod inspect;
pub mod market;
pub mod plugins;
pub mod session;
pub mod snapshot;
pub mod system;
pub mod todo;
pub mod usage;
pub mod worktree;

use std::env;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

use crate::model::session::store::Store;
use crate::model::todo::TodoFile;
use crate::model::workspace::WorkspaceFile;
use crate::system::config::Config;
use crate::system::paths::Local;
use crate::system::problem::{Outcome, Problem};

/// 每個動作要用到的位置與設定
#[derive(Debug, Clone)]
pub struct Context {
    pub local: Local,
    pub config: Config,
    pub store: Store,
    pub workspace: WorkspaceFile,
    pub todos: TodoFile,
}

impl Context {
    /// 設定檔讀不懂時用預設值，另外回傳原因。視窗用：從 Finder 開啟時看不到 stderr，不能直接結束
    pub fn load_lenient() -> Outcome<(Self, Option<Problem>)> {
        let local = Local::from_environment()?;
        let (config, problem) = match Config::load(&local.config_file()) {
            Ok(config) => (config, None),
            Err(problem) => (Config::default(), Some(problem)),
        };
        let store = Store::new(&local.data(), &local.state(), &local.cache());
        let workspace = WorkspaceFile::new(local.workspace_file(), local.state().join("workspace.lock"));
        let todos = TodoFile::new(local.todos_file(), local.state().join("todos.lock"));
        Ok((Self { local, config, store, workspace, todos }, problem))
    }
}

#[cfg(test)]
impl Context {
    /// 測試用：所有位置都在 `root` 底下
    pub fn at(root: &Path) -> Self {
        let local = Local::at(root);
        let store = Store::new(&local.data(), &local.state(), &local.cache());
        let workspace = WorkspaceFile::new(local.workspace_file(), local.state().join("workspace.lock"));
        let todos = TodoFile::new(local.todos_file(), local.state().join("todos.lock"));
        Self { local, config: Config::default(), store, workspace, todos }
    }
}

/// 本程式的路徑，hook 與終端機腳本用它回頭呼叫
pub fn executable() -> Outcome<PathBuf> {
    env::current_exe().map_err(|error| Problem::Fatal(format!("找不到本程式的路徑：{error}")))
}
