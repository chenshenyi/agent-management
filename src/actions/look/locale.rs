//! 語系：有哪些、現在用哪個、換一個。視窗與命令列都呼叫這裡。英文是寫在程式裡的原文，其他的是語系 plugin。

use std::iter;

use crate::actions::Context;
use crate::actions::plugins;
use crate::model::settings::change;
use crate::system::config::{Change, apply};
use am_core::locale;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_market::locale::AppLocale;

/// 預設（英文）的名稱
pub const DEFAULT: &str = "default";

/// 選單上的一個語系
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// plugin 的名稱；`default` 是英文
    pub name: String,
    /// 用那個語言寫的名稱
    pub title: String,
    pub code: String,
}

/// 英文，加上裝好而且在用的語系 plugin
pub fn list(context: &Context) -> Vec<Entry> {
    let english = Entry { name: DEFAULT.to_owned(), title: "English".to_owned(), code: plugins::ENGLISH.to_owned() };
    let installed = plugins::locales(context).into_iter().filter_map(|(name, _, text)| {
        let found = AppLocale::parse(&text).ok()?;
        Some(Entry { name, title: found.name, code: found.code })
    });
    iter::once(english).chain(installed).collect()
}

/// 設定裡選的；空的是英文
pub fn chosen(context: &Context) -> String {
    let name = &context.config.appearance.language;
    if name.is_empty() { DEFAULT.to_owned() } else { name.clone() }
}

/// 照設定換掉整個行程的語系；選的不在了（解除安裝、停用）就是英文。回傳是不是真的換了
pub fn activate(context: &Context) -> bool {
    let wanted = chosen(context);
    if wanted == DEFAULT {
        // 最常見的情況不必讀 plugin 資料夾（每個命令都會經過這裡）
        return locale::activate(None);
    }
    let text = plugins::locales(context).into_iter().find(|(name, ..)| *name == wanted);
    let found = text.and_then(|(_, _, text)| AppLocale::parse(&text).ok());
    locale::activate(found.map(AppLocale::catalog))
}

/// 換語系要寫的設定；`name` 是 [`list`] 裡的名稱或語系代號。視窗與命令列都用它，再各自寫進設定檔
pub fn change_to(context: &Context, name: &str) -> Outcome<Change> {
    let all = list(context);
    let found = all
        .iter()
        .find(|one| one.name == name || one.code == name)
        .ok_or_else(|| Problem::Refused(trf!("No language {name} (`language list` shows all of them)", name)))?;
    let values = (found.name != DEFAULT).then(|| vec![found.name.clone()]);
    change("appearance.language", values).map_err(Problem::Refused)
}

/// 命令列：換語系並寫進設定檔；開著的視窗看到設定檔變了就跟著換
pub fn set(context: &Context, name: &str) -> Outcome {
    apply(&context.local.config_file(), &[change_to(context, name)?])
}
