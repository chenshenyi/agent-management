//! plugin 的主機端：內建的建立一次、狀態留在裡面；市集安裝的包成同一個介面，每次開一個行程。

use std::fmt::{self, Debug, Formatter};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::tabs::approval::Approvals;
use super::tabs::bookmarks::Bookmarks;
use super::tabs::changes::Changes;
use super::tabs::devices::Devices;
use super::tabs::files::Files;
use super::tabs::forge::Host;
use super::tabs::git::Git;
use super::tabs::heavy::Queue;
use super::tabs::memory::Memory;
use super::tabs::quick::Commands;
use super::tabs::search::Search;
use super::tabs::todo::Todo;
use crate::actions::Context;
use crate::actions::plugins::{self as market, Installed, Pool};
use am_core::locale::tr;
use am_forge::Forge;
use am_market::external::{MIN_INTERVAL, PERSISTENT};
use am_plugin::{Method, Plugin, Query, Response};
use am_system::awake::Awake;
use am_system::status::Status;

pub type Shared = Arc<Mutex<dyn Plugin>>;

/// 沒寫間隔的外部 plugin 幾秒問一次
const INTERVAL: u64 = 30;

struct External {
    context: Context,
    installed: Installed,
    /// 常駐連線（協定 3）共用的行程表
    pool: Arc<Pool>,
}

impl Plugin for External {
    fn interval(&self) -> Duration {
        Duration::from_secs(match self.installed.manifest.interval {
            0 => INTERVAL,
            seconds => seconds.max(MIN_INTERVAL),
        })
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if self.installed.manifest.protocol == PERSISTENT {
            self.pool.ask(&self.context, &self.installed, method.name(), query)
        } else {
            market::ask(&self.context, &self.installed, method.name(), query)
        }
    }
}

/// 問一件事；要在背景執行緒叫
pub fn call(plugin: &Shared, method: Method, query: &Query) -> Result<Response, String> {
    plugin
        .lock()
        .map_err(|_poisoned| tr("This extension crashed earlier; reopen the window and try again").to_owned())?
        .call(method, query)
}

pub fn external(context: Context, installed: Installed, pool: Arc<Pool>) -> Shared {
    Arc::new(Mutex::new(External { context, installed, pool }))
}

/// 照狀態列上的順序；名稱是 plugin 目錄裡的 id
pub struct Builtins([(&'static str, Shared, &'static [Method]); 15]);

impl Debug for Builtins {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Builtins")
    }
}

impl Builtins {
    pub fn new(context: &Context) -> Self {
        let status = &[Method::Statusbar][..];
        let host = &[Method::Card][..];
        Self([
            ("files", Arc::new(Mutex::new(Files::new(context.clone()))), &[Method::Tab][..]),
            ("github", Arc::new(Mutex::new(Host::new(context.clone(), Forge::GitHub))), host),
            ("gitlab", Arc::new(Mutex::new(Host::new(context.clone(), Forge::GitLab))), host),
            ("git", Arc::new(Mutex::new(Git::new(context.clone()))), &[Method::Tab][..]),
            ("search", Arc::new(Mutex::new(Search::new(context.clone()))), &[Method::Tab][..]),
            ("snapshots", Arc::new(Mutex::new(Changes::new(context.clone()))), &[Method::Tab][..]),
            ("todo", Arc::new(Mutex::new(Todo::new(context.clone()))), &[Method::Tab][..]),
            ("quick", Arc::new(Mutex::new(Commands::new(context.clone()))), &[Method::Tab][..]),
            ("heavy", Arc::new(Mutex::new(Queue::new(context.clone()))), &[Method::Tab][..]),
            ("bookmarks", Arc::new(Mutex::new(Bookmarks::new(context.clone()))), &[Method::Tab][..]),
            ("memory", Arc::new(Mutex::new(Memory::new(context.clone()))), &[Method::Tab][..]),
            ("approval", Arc::new(Mutex::new(Approvals::new(context.clone()))), &[Method::Tab][..]),
            // 沒開著分頁時不必在背景問：列裝置要跑外部指令
            ("devices", Arc::new(Mutex::new(Devices::new(context.clone()))), &[]),
            ("awake", Arc::new(Mutex::new(Awake::default())), status),
            ("system", Arc::new(Mutex::new(Status::default())), status),
        ])
    }

    pub fn get(&self, name: &str) -> Option<Shared> {
        self.0.iter().find(|(known, ..)| *known == name).map(|(_, plugin, _)| Arc::clone(plugin))
    }

    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        self.0.iter().map(|(name, ..)| *name)
    }

    /// 這個內建 plugin 要定時問哪些事
    pub fn methods(&self, name: &str) -> &'static [Method] {
        self.0.iter().find(|(known, ..)| *known == name).map_or(&[], |(_, _, methods)| methods)
    }
}
