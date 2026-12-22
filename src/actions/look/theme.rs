//! 主題：有哪些、現在用哪個、換一個。視窗與命令列都呼叫這裡。

use crate::actions::Context;
use crate::actions::plugins;
use crate::model::settings::change;
use crate::system::config::{Change, apply};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_theme::Theme;

/// 預設主題的名稱
pub const DEFAULT: &str = "default";

/// 選單上的一個主題
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub title: String,
    pub theme: Theme,
}

/// 預設的，加上裝好而且在用的主題 plugin；每個都已經用預設補齊
pub fn list(context: &Context) -> Vec<Entry> {
    let base = Theme::builtin();
    let mut found = vec![Entry { name: DEFAULT.to_owned(), title: tr("Default").to_owned(), theme: base.clone() }];
    for (name, title, text) in plugins::themes(context) {
        if let Ok(theme) = Theme::parse(&text) {
            found.push(Entry { name, title, theme: theme.over(&base) });
        }
    }
    found
}

/// 設定裡選的主題名稱；空的是預設
pub fn chosen(context: &Context) -> String {
    let name = &context.config.appearance.theme;
    if name.is_empty() { DEFAULT.to_owned() } else { name.clone() }
}

/// 現在用的主題；選的主題不在了（解除安裝、停用）就退回預設
pub fn current(context: &Context) -> Theme {
    let wanted = chosen(context);
    if wanted == DEFAULT {
        // 最常見的情況不必掃 plugin 資料夾、讀主題檔（這裡每次重畫都會呼叫）
        return Theme::builtin();
    }
    let all = list(context);
    let found = all.iter().find(|one| one.name == wanted).or_else(|| all.first());
    found.map_or_else(Theme::builtin, |one| one.theme.clone())
}

/// 換主題要寫的設定；名稱要在 [`list`] 裡。視窗與命令列都用它，再各自寫進設定檔
pub fn change_to(context: &Context, name: &str) -> Outcome<Change> {
    if !list(context).iter().any(|one| one.name == name) {
        return Err(Problem::Refused(trf!("No theme {name} (`theme list` shows all of them)", name)));
    }
    let values = (name != DEFAULT).then(|| vec![name.to_owned()]);
    change("appearance.theme", values).map_err(Problem::Refused)
}

/// 命令列：換主題並寫進設定檔；開著的視窗看到設定檔變了就跟著換
pub fn set(context: &Context, name: &str) -> Outcome {
    apply(&context.local.config_file(), &[change_to(context, name)?])
}
