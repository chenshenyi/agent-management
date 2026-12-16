//! 命令列與視窗共用的動作。

pub mod open;
pub mod run;
pub mod session;
pub mod worktree;

use std::env;
use std::path::PathBuf;

use crate::model::session::store::Store;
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
}

impl Context {
    pub fn load() -> Outcome<Self> {
        let local = Local::from_environment()?;
        let config = Config::load(&local.config_file())?;
        let store = Store::new(local.sessions());
        let workspace = WorkspaceFile::new(local.workspace_file());
        Ok(Self { local, config, store, workspace })
    }
}

/// 本程式的路徑，hook 與終端機腳本用它回頭呼叫
pub fn executable() -> Outcome<PathBuf> {
    env::current_exe().map_err(|error| Problem::Fatal(format!("找不到本程式的路徑：{error}")))
}
