//! context 用量的對話框：打開時才問 Claude Code 各類占多少，並可以壓縮對話。

use std::rc::Rc;
use std::thread;

use slint::{ComponentHandle as _, ModelRc, SharedString};

use super::super::Gui;
use super::super::main::events::{announce, selected_session, with_session};
use super::super::main::view::list;
use super::super::ui::{AppWindow, ContextRow, DialogKind, Dialogs, Insight};
use super::{check, close, open};
use crate::actions::conversation::context::{amount, breakdown, category, compact, current};
use am_chat::context::Breakdown;
use am_core::locale::tr;
use am_core::problem::Outcome;

fn fill(insight: &Insight<'_>, found: &Breakdown) {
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
    insight.set_categories(list(rows.collect()));
    insight.set_model(found.model.as_str().into());
}

/// 選到的 session；還沒有對話時拒絕
pub fn show(gui: &Gui) {
    let (Some(window), Some(session)) = (gui.window.upgrade(), selected_session(gui)) else {
        return;
    };
    let context = gui.context.borrow().clone();
    let Some(used) = current(&context, &session.id) else {
        return gui.say(tr("This session has no conversation yet"));
    };
    let insight = window.global::<Insight<'_>>();
    insight.set_total(used.label().into());
    insight.set_model(SharedString::new());
    insight.set_categories(ModelRc::default());
    insight.set_keep(SharedString::new());
    insight.set_reading(true);
    open(&window, DialogKind::Context);
    // 不佔用「一次做一件」的那個位置：只是讀，期間還能做別的
    let sender = gui.jobs.0.clone();
    drop(thread::spawn(move || {
        let found = breakdown(&context, &session);
        drop(sender.send(Box::new(move |done: &Gui| arrived(done, &session.id, found))));
    }));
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
    let insight = window.global::<Insight<'_>>();
    insight.set_reading(false);
    if let Some(found) = check(&window, found) {
        fill(&insight, &found);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let insight = window.global::<Insight<'_>>();
    let opened = Rc::clone(gui);
    insight.on_open_context(move || show(&opened));
    let target = Rc::clone(gui);
    insight.on_compact(move |keep| {
        // 失敗的原因顯示在主畫面下方，不留著對話框
        if let Some(shown) = target.window.upgrade() {
            close(&shown);
        }
        with_session(&target, tr("Sending…"), move |context, one| compact(context, one, &keep), announce);
    });
}

/// plugin 移除，或選到別的 session 時收掉：不然會壓縮到另一段對話
pub fn leave(window: &AppWindow) {
    if window.global::<Dialogs<'_>>().get_kind() == DialogKind::Context {
        close(window);
    }
}
