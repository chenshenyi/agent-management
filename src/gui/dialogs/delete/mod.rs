//! 刪除歷史對話、移除 session 紀錄的確認視窗：先在背景查哪些在跑，列給使用者看過才刪、才停。

use std::collections::BTreeSet;

use slint::ComponentHandle as _;

use super::super::ui::{DialogKind, Dialogs};
use super::super::{Gui, inspector, terminal};
use super::{Confirm, ask_confirm, close};
use crate::actions::Context;
use crate::actions::session::past::delete::{self, Item, Report, Running, What};
use am_core::locale::tr;
use am_core::trf;

/// 確認視窗最多列幾個名稱
const LISTED: usize = 5;

/// 使用者看過、按下去要做的事
#[derive(Debug, Clone)]
pub struct Plan {
    what: What,
    ids: Vec<String>,
    /// 視窗列出來正在跑的；只有這些可以停
    stoppable: BTreeSet<String>,
}

fn listed<'a>(lines: impl ExactSizeIterator<Item = String> + 'a) -> String {
    let rest = lines.len().saturating_sub(LISTED);
    let mut shown: Vec<String> = lines.take(LISTED).collect();
    if rest > 0 {
        shown.push(trf!("and {count} more", count = rest));
    }
    shown.join("\n")
}

fn place(running: Running) -> String {
    match running {
        Running::Background => tr("in the background").to_owned(),
        Running::Terminal => tr("in a terminal opened by this app").to_owned(),
        Running::Outside(pid) => trf!("in another terminal (process {pid})", pid),
        Running::Unidentified => tr("elsewhere, by a process that cannot be identified; it is not deleted").to_owned(),
    }
}

/// 標題、說明、正在跑的、按鈕
fn texts(what: &What, items: &[Item]) -> [String; 4] {
    let (heading, mut body, label) = match (what, items) {
        (What::Records, [one]) => (
            tr("Remove session record"),
            trf!(
                "Remove the record of “{title}”? The snapshots taken before each message are deleted too and cannot be recovered. The working directory and the Claude Code conversation stay; you can resume it later from past sessions.",
                title = one.title
            ),
            tr("Remove"),
        ),
        _ => (
            tr("Delete conversations"),
            trf!(
                "Move these {count} to the Trash? You can get them back from the Trash. They also disappear from Claude Code's own resume list.",
                count = items.len()
            ),
            tr("Move to Trash"),
        ),
    };
    if matches!(what, What::Conversations(_)) {
        body = format!("{body}\n\n{}", listed(items.iter().map(|one| trf!("“{title}”", title = one.title))));
        if items.iter().any(|one| one.managed) {
            let note = tr(
                "Those in the sidebar are removed from it too; the snapshots taken before each message are deleted and cannot be recovered.",
            );
            body = format!("{body}\n\n{note}");
        }
    }
    let running: Vec<(&Item, Running)> = items.iter().filter_map(|one| Some((one, one.running?))).collect();
    if running.is_empty() {
        return [heading.to_owned(), body, String::new(), label.to_owned()];
    }
    let lines = running.iter().map(|(one, at)| trf!("“{title}”: {place}", title = one.title, place = place(*at)));
    let warning = format!("{}\n{}", tr("Running now; they are stopped first:"), listed(lines));
    let stops = running.iter().any(|(_, at)| *at != Running::Unidentified);
    [heading.to_owned(), body, warning, if stops { tr("Stop and delete") } else { label }.to_owned()]
}

/// 查清楚再開確認視窗
pub fn ask(gui: &Gui, what: What, ids: Vec<String>) {
    let (asked, chosen) = (what.clone(), ids.clone());
    let work = move |context: &Context| delete::survey(context, &asked, &chosen);
    gui.spawn(tr("Checking…"), work, move |done, items| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        if shown.global::<Dialogs<'_>>().get_kind() != DialogKind::None {
            return done.say(tr("Close the open dialog first"));
        }
        let stoppable = items.iter().filter(|one| one.running.is_some()).map(|one| one.id.clone()).collect();
        let [heading, body, warning, label] = texts(&what, &items);
        let plan = Plan { what, ids, stoppable };
        ask_confirm(done, &shown, [&heading, &body, &warning, &label], Confirm::Delete(plan));
    });
}

/// 按下確認：背景刪除。全部刪掉就關視窗；有沒刪成的留著視窗寫原因，再按一次只重試那幾個
pub(super) fn run(gui: &Gui, plan: Plan) {
    let asked = plan.clone();
    let trash = gui.history.borrow().trash;
    let work = move |context: &Context| delete::delete(context, &asked.what, &asked.ids, &asked.stoppable, trash);
    gui.spawn(tr("Deleting…"), work, move |done, report| finished(done, plan, &report));
}

fn finished(gui: &Gui, mut plan: Plan, report: &Report) {
    for id in &report.terminals {
        terminal::remove(gui, id);
    }
    let summary = report.summary();
    gui.say(&summary);
    if report.removed.iter().any(|id| gui.selected.borrow().strip_prefix("session:") == Some(id.as_str())) {
        gui.select("");
    }
    gui.rescan();
    inspector::reload_past(gui);
    let Some(shown) = gui.window.upgrade() else {
        return;
    };
    if report.problems.is_empty() {
        close(&shown);
    } else {
        plan.ids = report.problems.iter().map(|one| one.id.clone()).collect();
        gui.dialog.borrow_mut().confirm = Some(Confirm::Delete(plan));
        shown.global::<Dialogs<'_>>().set_message(summary.into());
    }
}

#[cfg(test)]
mod tests;
