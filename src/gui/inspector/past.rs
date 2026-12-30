//! 資料夾頁的歷史對話：列出 Claude Code 在這個資料夾做過的，挑一段納入管理後接續，或選幾段刪掉。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::Gui;
use super::super::dialogs::delete;
use super::super::main::queue::picked;
use super::super::main::view::{list, sync};
use super::super::ui::{AppWindow, Inspector, PastList, PastRow};
use super::{Load, load, with_window};
use crate::actions::session::past::delete::What;
use crate::actions::session::past::{self, Entry};
use crate::actions::{Context, fileops};
use crate::model::session::Session;
use crate::model::session::State;
use crate::model::workspace::tree::Item;
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 先列幾段，「顯示更多」一次再加幾段
const FIRST: usize = 20;
const MORE: usize = 30;

#[derive(Debug)]
pub struct History {
    /// 清單是哪個資料夾的；換了就從頭來
    directory: PathBuf,
    limit: usize,
    /// 現在列著的，照畫面的順序
    ids: Vec<String>,
    picking: bool,
    picked: BTreeSet<String>,
    /// 上一次點的那一段，Shift 從這裡算起
    anchor: Option<String>,
    /// 移到垃圾桶的做法；測試換成假的
    pub trash: fn(&Path) -> Outcome,
}

impl Default for History {
    fn default() -> Self {
        Self {
            directory: PathBuf::new(),
            limit: FIRST,
            ids: Vec::new(),
            picking: false,
            picked: BTreeSet::new(),
            anchor: None,
            trash: fileops::move_to_trash,
        }
    }
}

impl History {
    fn stop_picking(&mut self) {
        self.picking = false;
        self.picked.clear();
        self.anchor = None;
    }

    /// 選到的，照畫面的順序
    fn chosen(&self) -> Vec<String> {
        self.ids.iter().filter(|id| self.picked.contains(*id)).cloned().collect()
    }
}

fn row(entry: &Entry) -> PastRow {
    PastRow {
        id: entry.past.id.as_str().into(),
        title: entry.past.title.as_str().into(),
        when: entry.modified_label().into(),
        preview: entry.past.preview.as_str().into(),
        managed: entry.managed,
    }
}

/// 把選取的狀態放上視窗
fn show(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let history = gui.history.borrow();
    let page = window.global::<PastList<'_>>();
    let checked: Vec<bool> = history.ids.iter().map(|id| history.picked.contains(id)).collect();
    sync(&page.get_picked(), checked, PartialEq::eq, |new| page.set_picked(new));
    page.set_count(i32::try_from(history.picked.len()).unwrap_or(i32::MAX));
    page.set_picking(history.picking);
}

pub fn clear(gui: &Gui) {
    with_window(gui, |window, inspector| {
        inspector.set_past(list(Vec::new()));
        window.global::<PastList<'_>>().set_more(false);
    });
    gui.history.replace_with(|before| History { trash: before.trash, ..History::default() });
    show(gui);
}

/// 重讀目前資料夾的歷史（背景）
pub fn reload(gui: &Gui) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return clear(gui);
    };
    if gui.history.borrow().directory != target.directory {
        clear(gui);
        gui.history.borrow_mut().directory.clone_from(&target.directory);
    }
    let limit = gui.history.borrow().limit;
    let context = gui.context.borrow().clone();
    load(
        gui,
        Load::Past,
        // 多讀一段才知道後面還有沒有
        move || past::history(&context, &target.directory, limit.saturating_add(1)),
        move |done, outcome: Outcome<Vec<Entry>>| {
            let mut entries = outcome.unwrap_or_default();
            let more = entries.len() > limit;
            entries.truncate(limit);
            {
                let mut history = done.history.borrow_mut();
                history.ids = entries.iter().map(|one| one.past.id.clone()).collect();
                let ids: BTreeSet<String> = history.ids.iter().cloned().collect();
                history.picked.retain(|id| ids.contains(id));
                if history.ids.is_empty() {
                    history.stop_picking();
                }
            }
            let rows: Vec<_> = entries.iter().map(row).collect();
            with_window(done, |window, inspector| {
                sync(&inspector.get_past(), rows, PartialEq::eq, |new| inspector.set_past(new));
                window.global::<PastList<'_>>().set_more(more);
            });
            show(done);
        },
    );
}

fn resume(gui: &Gui, id: &str) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    let id = id.to_owned();
    let work = move |context: &Context| -> Outcome<Session> { past::adopt(context, &target.directory, &id, None) };
    gui.spawn(tr("Resuming…"), work, |done, outcome| {
        let adopted = outcome.map_err(|problem| done.say(&problem.to_string())).ok();
        if let Some(session) = adopted {
            done.select(&Item::Session { id: session.id, state: State::Idle }.key());
            done.rescan();
        }
    });
}

/// 開確認視窗刪這幾段
fn ask(gui: &Gui, ids: Vec<String>) {
    let directory = gui.history.borrow().directory.clone();
    if !ids.is_empty() {
        delete::ask(gui, What::Conversations(directory), ids);
    }
}

/// 點了第 `index` 列：Command 加減這一段，Shift 選到這裡；選取中的單純點擊也是加減
fn choose(gui: &Gui, index: usize, command: bool, shift: bool) {
    {
        let mut history = gui.history.borrow_mut();
        let Some(id) = history.ids.get(index).cloned() else {
            return;
        };
        let before = history.ids.iter().map(|one| history.picked.contains(one)).collect();
        let anchor = history.anchor.as_ref().and_then(|at| history.ids.iter().position(|one| one == at));
        let after = picked(before, anchor, index, command || !shift, shift);
        history.picked = history.ids.iter().zip(after).filter(|(_, on)| *on).map(|(one, _)| one.clone()).collect();
        history.picking = true;
        // Shift 之後再按 Shift 仍從同一段算起
        if !shift || anchor.is_none() {
            history.anchor = Some(id);
        }
    }
    show(gui);
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let resuming = Rc::clone(gui);
    window.global::<Inspector<'_>>().on_resume_past(move |id| resume(&resuming, &id));
    let asking = Rc::clone(gui);
    window.global::<Inspector<'_>>().on_forget_past(move |id, _| ask(&asking, vec![id.to_string()]));
    let page = window.global::<PastList<'_>>();
    let choosing = Rc::clone(gui);
    page.on_choose(move |index, command, shift| {
        if let Ok(index) = usize::try_from(index) {
            choose(&choosing, index, command, shift);
        }
    });
    let starting = Rc::clone(gui);
    page.on_start(move || {
        starting.history.borrow_mut().picking = true;
        show(&starting);
    });
    let cancelling = Rc::clone(gui);
    page.on_cancel(move || {
        cancelling.history.borrow_mut().stop_picking();
        show(&cancelling);
    });
    let selecting = Rc::clone(gui);
    page.on_select_all(move || {
        {
            let mut history = selecting.history.borrow_mut();
            history.picked = history.ids.iter().cloned().collect();
        }
        show(&selecting);
    });
    let removing = Rc::clone(gui);
    page.on_remove_picked(move || {
        let ids = removing.history.borrow().chosen();
        ask(&removing, ids);
    });
    let extending = Rc::clone(gui);
    page.on_show_more(move || {
        {
            let mut history = extending.history.borrow_mut();
            history.limit = history.limit.saturating_add(MORE);
        }
        reload(&extending);
    });
}
