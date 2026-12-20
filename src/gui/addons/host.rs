//! plugin 的主機端：內建的建立一次、狀態留在裡面；市集安裝的包成同一個介面，每次開一個行程。

use std::fmt::{self, Debug, Formatter};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::actions::Context;
use crate::actions::plugins::{self as market, Installed};
use am_market::external::MIN_INTERVAL;
use am_plugin::{Method, Plugin, Query, Response};
use am_system::awake::Awake;
use am_system::status::Status;

pub type Shared = Arc<Mutex<dyn Plugin>>;

/// 沒寫間隔的外部 plugin 幾秒問一次
const INTERVAL: u64 = 30;

struct External {
    context: Context,
    installed: Installed,
}

impl Plugin for External {
    fn interval(&self) -> Duration {
        Duration::from_secs(match self.installed.manifest.interval {
            0 => INTERVAL,
            seconds => seconds.max(MIN_INTERVAL),
        })
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        market::ask(&self.context, &self.installed, method.name(), query)
    }
}

/// 問一件事；要在背景執行緒叫
pub fn call(plugin: &Shared, method: Method, query: &Query) -> Result<Response, String> {
    plugin.lock().map_err(|_poisoned| "這個 plugin 之前當掉了，重開視窗再試".to_owned())?.call(method, query)
}

pub fn external(context: Context, installed: Installed) -> Shared {
    Arc::new(Mutex::new(External { context, installed }))
}

/// 照狀態列上的順序；名稱是 plugin 目錄裡的 id
pub struct Builtins([(&'static str, Shared); 2]);

impl Default for Builtins {
    fn default() -> Self {
        Self([("awake", Arc::new(Mutex::new(Awake::default()))), ("system", Arc::new(Mutex::new(Status::default())))])
    }
}

impl Debug for Builtins {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Builtins")
    }
}

impl Builtins {
    pub fn get(&self, name: &str) -> Option<Shared> {
        self.0.iter().find(|(known, _)| *known == name).map(|(_, plugin)| Arc::clone(plugin))
    }

    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        self.0.iter().map(|(name, _)| *name)
    }
}
