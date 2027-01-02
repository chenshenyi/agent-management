//! context 用量的對話框：打開時才問 Claude Code 各類占多少，並可以壓縮對話。

use std::rc::Rc;

use slint::{ComponentHandle as _, ModelRc, SharedString};

use super::super::{check, close, open, trust};
use crate::actions::conversation::context::{amount, breakdown, category, compact, current};
use crate::gui::Gui;
use crate::gui::main::events::{announce, selected_session};
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, ContextRow, ContextUsage, DialogKind, Dialogs};
use am_chat::context::Breakdown;
use am_core::locale::tr;
use am_core::problem::Outcome;

fn fill(usage: &ContextUsage<'_>, found: &Breakdown) {
    let whole: u64 = found.categories.iter().map(|one| one.tokens).fold(0, u64::saturating_add).max(1);
    // 千分比夠細，也不必把大數字轉成浮點數
    let share = |tokens: u64| {
        let thousandths = tokens.saturating_mul(1000).checked_div(whole).unwrap_or_default();
        f32::from(u16::try_from(thousandths).unwrap_or(1000)) / 1000.0
    };
    let rows = found.categories.iter().map(|one| ContextRow {
        name: category(&one.name).into(),
        tokens: amount(one.tokens).into(),
        share: share(one.tokens),
    });
    usage.set_categories(list(rows.collect()));
    usage.set_model(found.model.as_str().into());
}

/// 選到的 session；還沒有對話時拒絕
pub fn show(gui: &Gui) {
    let (Some(window), Some(session)) = (gui.window.upgrade(), selected_session(gui)) else {
        return;
    };
    let Some(used) = current(&gui.context.borrow(), &session.id) else {
        return gui.warn(tr("This session has no conversation yet"));
    };
    let usage = window.global::<ContextUsage<'_>>();
    usage.set_total(used.label().into());
    usage.set_model(SharedString::new());
    usage.set_categories(ModelRc::default());
    usage.set_keep(SharedString::new());
    usage.set_reading(true);
    open(&window, DialogKind::Context);
    let id = session.id.clone();
    gui.background(move |context| breakdown(context, &session), move |done, found| arrived(done, &id, found));
}

/// 讀好了；期間關掉對話框或選了別的 session 就不用了
fn arrived(gui: &Gui, id: &str, found: Outcome<Breakdown>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let shown = window.global::<Dialogs<'_>>().get_kind() == DialogKind::Context;
    if !shown || selected_session(gui).is_none_or(|one| one.id != id) {
        return;
    }
    let usage = window.global::<ContextUsage<'_>>();
    usage.set_reading(false);
    if let Some(found) = check(&window, found) {
        fill(&usage, &found);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let usage = window.global::<ContextUsage<'_>>();
    let opened = Rc::clone(gui);
    usage.on_open(move || show(&opened));
    let target = Rc::clone(gui);
    usage.on_compact(move |keep| {
        // 失敗的原因顯示在主畫面下方，不留著對話框
        if let Some(shown) = target.window.upgrade() {
            close(&shown);
        }
        trust::with_session(&target, tr("Sending…"), move |context, one| compact(context, one, &keep), announce);
    });
}
