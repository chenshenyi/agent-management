//! 移除與加回 plugin。移除只是停用：畫面與背景工作停掉，程式還在執行檔裡。

mod depends;
mod install;
mod market;
mod pool;
mod run;
mod store;

pub use depends::{active, languages, required, themes};
pub use install::{Consent, install, set_grant, uninstall};
pub use market::{Preview, add, listed, preview, refresh, remove};
pub use pool::Pool;
pub use run::ask;
pub use store::{Installed, by_name, changed_marker, installed, installed_size, marketplaces};

use super::Context;
use crate::model::plugins;
use crate::model::settings::{DISABLED, change};
use crate::system::config::apply;
use am_core::problem::{Outcome, Problem};

/// 停用清單改幾項後寫回設定檔；有一個不認得就都不改
pub fn set_enabled(context: &Context, ids: &[String], enabled: bool) -> Outcome {
    let file = context.local.config_file();
    let mut disabled = context.config.plugins.disabled.clone();
    disabled.retain(|one| !ids.contains(one));
    if !enabled {
        disabled.extend_from_slice(ids);
    }
    let found = installed(context);
    let unknown = ids.iter().find(|id| !plugins::exists(id) && !found.iter().any(|one| one.manifest.name == **id));
    if let Some(id) = unknown {
        return Err(Problem::Refused(format!("沒有這個 plugin：{id}")));
    }
    let values = (!disabled.is_empty()).then_some(disabled);
    apply(&file, &[change(DISABLED, values).map_err(Problem::Refused)?])
}

/// 要用某個功能前確認沒被移除
pub fn require(context: &Context, id: &str) -> Outcome {
    let all = installed(context);
    let satisfied = all
        .iter()
        .find(|one| one.manifest.name == id)
        .map_or_else(|| context.config.enabled(id), |one| active(context, &all, one));
    if satisfied {
        return Ok(());
    }
    Err(Problem::Refused(format!("plugin {id} 或它需要的 plugin 已移除；`plugin enable {id}` 加回來")))
}
