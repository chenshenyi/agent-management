//! 移除與加回 plugin。移除只是停用：畫面與背景工作停掉，程式還在執行檔裡。

use super::{Context, market};
use crate::model::plugins;
use crate::model::settings::{DISABLED, change};
use crate::system::config::apply;
use crate::system::problem::{Outcome, Problem};

/// 目前停用清單改一項後寫回設定檔
pub fn set_enabled(context: &Context, id: &str, enabled: bool) -> Outcome {
    let file = context.local.config_file();
    let mut disabled = context.config.plugins.disabled.clone();
    disabled.retain(|one| one != id);
    if !enabled {
        disabled.push(id.to_owned());
    }
    if !plugins::exists(id) && !market::installed(context).iter().any(|one| one.manifest.name == id) {
        return Err(Problem::Refused(format!("沒有這個 plugin：{id}")));
    }
    let values = (!disabled.is_empty()).then_some(disabled);
    apply(&file, &[change(DISABLED, values).map_err(Problem::Refused)?])
}

/// 要用某個功能前確認沒被移除
pub fn require(context: &Context, id: &str) -> Outcome {
    if context.config.enabled(id) {
        return Ok(());
    }
    Err(Problem::Refused(format!("plugin {id} 已移除；`plugin enable {id}` 加回來")))
}
