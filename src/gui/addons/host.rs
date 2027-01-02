//! plugin 的主機端：內建的建立一次、狀態留在裡面；市集安裝的包成同一個介面，每次開一個行程。

use std::fmt::{self, Debug, Formatter};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::tabs::approval::Approvals;
use super::tabs::changes::Changes;
use super::tabs::cleanup::Cleanup;
use super::tabs::devices::Devices;
use super::tabs::files::Files;
use super::tabs::forge::inbox::Inbox;
use super::tabs::forge::issue::page::PAGE as ISSUE_PAGE;
use super::tabs::forge::milestone::Milestones;
use super::tabs::forge::mr::page::PAGE;
use super::tabs::forge::pipeline::Pipelines;
use super::tabs::forge::release::page::PAGE as RELEASE_PAGE;
use super::tabs::forge::tag::Tags;
use super::tabs::forge::{issue, mr, release};
use super::tabs::git::GitPart;
use super::tabs::heavy::Queue;
use super::tabs::memory::Memory;
use super::tabs::places;
use super::tabs::quick::Commands;
use super::tabs::search::Search;
use super::tabs::todo::Todo;
use crate::actions::Context;
use crate::actions::plugins::{self as market, Installed, Pool};
use am_core::locale::tr;
use am_forge::Forge;
use am_forge::cards::Cards;
use am_market::external::{MIN_INTERVAL, PERSISTENT};
use am_plugin::{Method, Plugin, Query, Response};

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
        let mut found = if self.installed.manifest.protocol == PERSISTENT {
            self.pool.ask(&self.context, &self.installed, method.name(), query)
        } else {
            market::ask(&self.context, &self.installed, method.name(), query)
        }?;
        // 資料夾清單在這裡（背景執行緒）填：掃描可能要一下子
        if let Some(choose) = &mut found.choose
            && let Some(except) = choose.folders.take()
        {
            choose.options = places::list(&self.context, Path::new(&except)).map_err(|problem| problem.to_string())?;
        }
        Ok(found)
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

/// 照狀態列上的順序；名稱是 plugin 目錄裡的 id，Git 的另外四個功能各有自己的名稱
pub struct Builtins([(&'static str, Shared, &'static [Method]); 27]);

impl Debug for Builtins {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Builtins")
    }
}

impl Builtins {
    pub fn new(context: &Context) -> Self {
        // 分頁不在這裡問：開著時由 `tab` 照看的資料夾問
        let host = &[Method::Card][..];
        let none = &[][..];
        let [changes, compare, branches, stashes, history] = GitPart::all(context.clone());
        let (requests, request_page) = mr::pair(context);
        let (issues, issue_page) = issue::pair(context);
        let (releases, release_page) = release::pair(context);
        Self([
            ("files", Arc::new(Mutex::new(Files::new(context.clone()))), none),
            ("github", Arc::new(Mutex::new(Cards::new(Forge::GitHub))), host),
            ("gitlab", Arc::new(Mutex::new(Cards::new(Forge::GitLab))), host),
            ("mr", Arc::new(Mutex::new(requests)), none),
            (PAGE, Arc::new(Mutex::new(request_page)), none),
            ("issue", Arc::new(Mutex::new(issues)), none),
            (ISSUE_PAGE, Arc::new(Mutex::new(issue_page)), none),
            ("pipeline", Arc::new(Mutex::new(Pipelines::new(context.clone()))), none),
            ("milestone", Arc::new(Mutex::new(Milestones::new(context.clone()))), none),
            ("release", Arc::new(Mutex::new(releases)), none),
            (RELEASE_PAGE, Arc::new(Mutex::new(release_page)), none),
            ("tag", Arc::new(Mutex::new(Tags::new(context.clone()))), none),
            ("inbox", Arc::new(Mutex::new(Inbox::new(context.clone()))), none),
            ("git", Arc::new(Mutex::new(changes)), none),
            ("compare", Arc::new(Mutex::new(compare)), none),
            ("branches", Arc::new(Mutex::new(branches)), none),
            ("stashes", Arc::new(Mutex::new(stashes)), none),
            ("history", Arc::new(Mutex::new(history)), none),
            ("search", Arc::new(Mutex::new(Search::new(context.clone()))), none),
            ("snapshots", Arc::new(Mutex::new(Changes::new(context.clone()))), none),
            ("todo", Arc::new(Mutex::new(Todo::new(context.clone()))), none),
            ("quick", Arc::new(Mutex::new(Commands::new(context.clone()))), none),
            ("heavy", Arc::new(Mutex::new(Queue::new(context.clone()))), none),
            ("cleanup", Arc::new(Mutex::new(Cleanup::new(context.clone()))), none),
            ("memory", Arc::new(Mutex::new(Memory::new(context.clone()))), none),
            ("approval", Arc::new(Mutex::new(Approvals::new(context.clone()))), none),
            ("devices", Arc::new(Mutex::new(Devices::new(context.clone()))), none),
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

#[cfg(test)]
mod tests {
    use am_plugin::Method;

    use super::Builtins;
    use crate::actions::Context;

    /// 分頁開著時由 `tab` 問：定時在背景問沒有資料夾可看，只會記下假的錯誤
    #[test]
    fn no_tab_is_asked_in_the_background() {
        let root = tempfile::tempdir().unwrap();
        let builtins = Builtins::new(&Context::at(root.path()));
        for name in builtins.names() {
            assert!(!builtins.methods(name).contains(&Method::Tab), "{name}");
        }
    }
}
