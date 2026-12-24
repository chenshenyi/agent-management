//! 命令列與視窗共用的動作。

pub mod approval;
pub mod background;
pub mod claude;
pub mod commands;
pub mod config;
pub mod conversation;
pub mod fileops;
pub mod filter;
pub mod heavy;
pub mod inspect;
pub mod jump;
pub mod look;
pub mod plugins;
pub mod quick;
pub mod remark;
pub mod remote;
pub mod session;
pub mod snapshot;
pub mod system;
pub mod todo;
pub mod usage;
pub mod web;
pub mod worktree;

use am_core::trf;
use std::env;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

pub use look::{locale, theme};

use crate::model::approval::ApprovalFile;
use crate::model::bookmark::BookmarkFile;
use crate::model::device::DeviceFile;
use crate::model::plugins as catalog;
use crate::model::quick::QuickFile;
use crate::model::remark::RemarkFile;
use crate::model::review::ReviewFile;
use crate::model::session::store::Store;
use crate::model::workspace::WorkspaceFile;
use crate::system::config::Config;
use am_core::locale::tr;
use am_core::paths::Local;
use am_core::problem::{Outcome, Problem};
use am_todo::TodoFile;

/// 這個行程是不是 Claude Code 的工具跑出來的
pub fn inside_claude() -> bool {
    env::var_os("CLAUDECODE").is_some()
}

/// 只有使用者自己能做的事，在 Claude Code 裡就用 `message` 拒絕。
/// 擋的是 agent 順手做，不是安全邊界：同一個使用者的程式要改檔案還是改得到
pub fn only_user(message: &str) -> Outcome {
    if inside_claude() { Err(Problem::Refused(message.to_owned())) } else { Ok(()) }
}

/// claude 執行的指令不能放寬自己的權限
pub fn refuse_agents() -> Outcome {
    only_user(tr("Commands run inside Claude Code cannot change what it is allowed to do"))
}

/// 每個動作要用到的位置與設定
#[derive(Debug, Clone)]
pub struct Context {
    pub local: Local,
    pub config: Config,
    pub store: Store,
    pub workspace: WorkspaceFile,
    pub todos: TodoFile,
    pub quick: QuickFile,
    pub approvals: ApprovalFile,
    pub remarks: RemarkFile,
    pub reviews: ReviewFile,
    pub bookmarks: BookmarkFile,
    pub devices: DeviceFile,
}

impl Context {
    /// 設定檔讀不懂時用預設值，另外回傳原因。視窗用：從 Finder 開啟時看不到 stderr，不能直接結束
    pub fn load_lenient() -> Outcome<(Self, Option<Problem>)> {
        let local = Local::from_environment()?;
        local.protect();
        let (config, problem) = match Config::load(&local.config_file()) {
            Ok(config) => (config, None),
            Err(problem) => (Config::default(), Some(problem)),
        };
        let store = Store::new(&local.data(), &local.state(), &local.cache());
        let workspace = WorkspaceFile::new(local.workspace_file(), local.state().join("workspace.lock"));
        let todos = TodoFile::new(local.todos_file(), local.state().join("todos.lock"));
        let quick = QuickFile::new(local.quick_file(), local.state().join("quick.lock"));
        let approvals = ApprovalFile::new(local.approvals_file(), local.state().join("approvals.lock"));
        let remarks = RemarkFile::new(local.remarks_file(), local.state().join("comments.lock"));
        let reviews = ReviewFile::new(local.reviews_file(), local.state().join("reviews.lock"));
        let bookmarks = BookmarkFile::new(local.bookmarks_file(), local.state().join("bookmarks.lock"));
        let devices = DeviceFile::new(local.devices_file(), local.state().join("devices.lock"));
        Ok((
            Self { local, config, store, workspace, todos, quick, approvals, remarks, reviews, bookmarks, devices },
            problem,
        ))
    }

    /// 這個 plugin（內建或外部的名稱）在用：沒被移除，它依賴的內建 plugin 也沒有
    pub fn enabled(&self, plugin: &str) -> bool {
        catalog::enabled(&self.config, plugin)
    }

    /// 重讀設定檔。視窗開著時一直留著的複本（分頁 plugin）回答之前用，才跟得上設定的改動；讀不懂時留著原本的
    pub fn refresh(&mut self) {
        if let Ok(config) = Config::load(&self.local.config_file()) {
            self.config = config;
        }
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
        let quick = QuickFile::new(local.quick_file(), local.state().join("quick.lock"));
        let approvals = ApprovalFile::new(local.approvals_file(), local.state().join("approvals.lock"));
        let remarks = RemarkFile::new(local.remarks_file(), local.state().join("comments.lock"));
        let reviews = ReviewFile::new(local.reviews_file(), local.state().join("reviews.lock"));
        let bookmarks = BookmarkFile::new(local.bookmarks_file(), local.state().join("bookmarks.lock"));
        let devices = DeviceFile::new(local.devices_file(), local.state().join("devices.lock"));
        Self {
            local,
            config: Config::default(),
            store,
            workspace,
            todos,
            quick,
            approvals,
            remarks,
            reviews,
            bookmarks,
            devices,
        }
    }
}

/// 本程式的路徑，hook 與終端機腳本用它回頭呼叫
pub fn executable() -> Outcome<PathBuf> {
    // 單元測試的執行檔把子命令當成測試篩選，叫自己會又跑起同一個測試，不斷繁殖
    if cfg!(test) {
        return Ok(PathBuf::from("/usr/bin/false"));
    }
    env::current_exe().map_err(|error| Problem::Fatal(trf!("Could not find the path of this app: {error}", error)))
}
