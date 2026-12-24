//! 輸入框旁的 context 用量。

use slint::ComponentHandle as _;

use crate::actions::conversation::context::{Fill, amount};
use crate::gui::ui::{AppWindow, ContextUsage};
use am_core::locale::tr;

/// 用到幾成以上換顏色提醒
const HIGH: u64 = 70;

/// 放上選到的 session 的用量；移除了或還沒有回覆是 `None`
pub fn show(window: &AppWindow, fill: Option<Fill>) {
    let usage = window.global::<ContextUsage<'_>>();
    let percent = fill.and_then(Fill::percent);
    let label = fill.map_or_default(|one| percent.map_or_else(|| amount(one.used), |share| format!("{share}%")));
    usage.set_label(label.into());
    usage.set_high(percent.is_some_and(|share| share >= HIGH));
    usage.set_hint(fill.map_or_default(|one| format!("{} · {}", tr("Context usage"), one.label())).into());
}
