//! 清理用不到的 worktree：在背景找，勾選後一次移除。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::main::view::{list, short};
use super::super::ui::{AppWindow, DialogKind, Dialogs, Settings, UnusedRow};
use super::{check, open};
use crate::actions::Context;
use crate::actions::usage::clock;
use crate::actions::worktree::clean::{self, Unused};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::{trf, trn};

/// 可以選的天數；0 是剛動過的也列
const DAYS: [u32; 4] = [0, 7, clean::DAYS, 30];

fn days(window: &AppWindow) -> u32 {
    let index = usize::try_from(window.global::<Dialogs<'_>>().get_idle_index()).unwrap_or_default();
    DAYS.get(index).copied().unwrap_or(clean::DAYS)
}

fn row(context: &Context, one: &Unused) -> UnusedRow {
    UnusedRow {
        path: one.path.display().to_string().into(),
        label: short(context, &one.path),
        branch: one.branch.as_str().into(),
        detail: trf!("Merged into {into}, last active {time}", into = one.into, time = clock(one.active)).into(),
        preview: one.preview.join("\n").into(),
        picked: false,
    }
}

fn show(window: &AppWindow, rows: Vec<UnusedRow>) {
    let dialogs = window.global::<Dialogs<'_>>();
    let picked = rows.iter().filter(|one| one.picked).count();
    dialogs.set_unused_picked(i32::try_from(picked).unwrap_or(i32::MAX));
    dialogs.set_unused(list(rows));
}

fn find(gui: &Gui, window: &AppWindow) {
    let days = days(window);
    let folder = gui.settings_target.borrow().clone();
    show(window, Vec::new());
    window.global::<Dialogs<'_>>().set_message(SharedString::new());
    let work = move |context: &Context| clean::find(context, folder.as_deref(), days);
    gui.spawn(tr("Checking worktrees…"), work, |done, outcome: Outcome<Vec<Unused>>| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        if let Some(found) = check(&shown, outcome) {
            let rows = found.iter().map(|one| row(&done.context.borrow(), one)).collect();
            show(&shown, rows);
        }
    });
}

/// 打開對話框並開始找
pub fn start(gui: &Gui, window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let labels =
        DAYS.map(|days| if days == 0 { tr("Any time").to_owned() } else { trn!(days, "{days} day" | "{days} days") });
    dialogs.set_idle_days(list(labels.iter().map(SharedString::from).collect()));
    let index = DAYS.iter().position(|one| *one == clean::DAYS).unwrap_or_default();
    dialogs.set_idle_index(i32::try_from(index).unwrap_or_default());
    open(window, DialogKind::Clean);
    find(gui, window);
}

fn pick(window: &AppWindow, path: &str, on: bool) {
    let unused = window.global::<Dialogs<'_>>().get_unused();
    let rows = unused.iter().map(|one| {
        let picked = if path.is_empty() || one.path == path { on } else { one.picked };
        UnusedRow { picked, ..one }
    });
    let rows = rows.collect();
    show(window, rows);
}

fn remove(gui: &Gui, window: &AppWindow) {
    let days = days(window);
    let rows = window.global::<Dialogs<'_>>().get_unused();
    let chosen: BTreeSet<PathBuf> =
        rows.iter().filter(|one| one.picked).map(|one| PathBuf::from(one.path.as_str())).collect();
    let picked = chosen.clone();
    let work = move |context: &Context| clean::remove(context, &chosen, days);
    gui.spawn(tr("Removing worktree…"), work, move |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        if let Some((_, problems)) = check(&shown, outcome) {
            // 還在的（沒移除成功的）留在清單上
            let unused = shown.global::<Dialogs<'_>>().get_unused();
            let left = unused.iter();
            let left = left
                .filter(|one| !picked.contains(Path::new(one.path.as_str())) || Path::new(one.path.as_str()).exists());
            let left = left.map(|one| UnusedRow { picked: false, ..one }).collect();
            show(&shown, left);
            shown.global::<Dialogs<'_>>().set_message(problems.join("\n").into());
        }
        done.rescan();
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    macro_rules! on {
        ($owner:expr, $event:ident, $action:expr) => {{
            let target = Rc::clone(gui);
            $owner.$event(move || {
                if let Some(shown) = target.window.upgrade() {
                    $action(&target, &shown);
                }
            });
        }};
    }
    on!(window.global::<Settings<'_>>(), on_clean_worktrees, start);
    let dialogs = window.global::<Dialogs<'_>>();
    on!(dialogs, on_find_unused, find);
    on!(dialogs, on_remove_unused, remove);
    let picking = window.as_weak();
    dialogs.on_pick_unused(move |path, on| {
        if let Some(shown) = picking.upgrade() {
            pick(&shown, &path, on);
        }
    });
}
