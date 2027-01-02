//! 排隊中的訊息：選取、拖曳換順序、合併、拿掉與改內容。

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString};

use super::super::dialogs::trust;
use super::super::ui::{AppWindow, QueuePick, QueuedMessage};
use super::super::{Gui, inspector};
use super::events::{announce, with_session};
use super::view::sync;
use crate::actions::Context;
use crate::actions::session::queue::{self, Chosen};
use crate::model::session::Session;
use crate::model::session::queue::Queued;
use am_chat::refs;
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 畫面上的一則
pub fn row(one: &Queued) -> QueuedMessage {
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let names: Vec<String> = one.attachments.iter().map(|path| name(path)).collect();
    QueuedMessage {
        summary: refs::summary(&one.prompt).lines().next().unwrap_or_default().into(),
        text: one.prompt.as_str().into(),
        attachments: names.join(tr(", ")).into(),
        selected: false,
    }
}

fn index_of(position: i32) -> Option<usize> {
    usize::try_from(position).ok()
}

fn number(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(-1)
}

/// 前面送出去幾則之後就是 `new`（後面可以多）；其他改法是 `None`
fn sent(old: &[QueuedMessage], new: &[QueuedMessage]) -> Option<usize> {
    (0..old.len()).find(|count| {
        let left = old.iter().skip(*count);
        left.clone().count() <= new.len() && left.zip(new).all(|(before, after)| before.text == after.text)
    })
}

/// 重讀之後的清單：改在原本的清單上，拖到一半與捲動位置才不會斷。
/// 前面的送出去時選取跟著往前挪；順序或內容變了、換了 session 就取消選取
pub fn keep(window: &AppWindow, session: &SharedString, mut rows: Vec<QueuedMessage>) -> ModelRc<QueuedMessage> {
    let shown = window.get_detail();
    let old: Vec<QueuedMessage> = shown.queued.iter().collect();
    let shift = Some(()).filter(|()| shown.id == *session).and_then(|()| sent(&old, &rows));
    if let Some(count) = shift {
        for (row, before) in rows.iter_mut().zip(old.iter().skip(count)) {
            row.selected = before.selected;
        }
    }
    let pick = window.global::<QueuePick<'_>>();
    if shift != Some(0) {
        // 指著的那一則換了位置：不接著拖，也不留著預覽
        pick.set_dragging(-1);
        pick.set_hovered(-1);
        pick.set_shown(-1);
        let anchor = shift.zip(index_of(pick.get_anchor())).and_then(|(count, anchor)| anchor.checked_sub(count));
        pick.set_anchor(anchor.map_or(-1, number));
    }
    pick.set_count(number(rows.iter().filter(|row| row.selected).count()));
    let mut kept = shown.queued;
    let current = kept.clone();
    sync(&current, rows, PartialEq::eq, |new| kept = new);
    kept
}

/// 點了一則之後選到哪些：Command 加減這一則，Shift 加上從上次點的到這一則，都沒按就全部取消
pub(in crate::gui) fn picked(
    mut selected: Vec<bool>,
    anchor: Option<usize>,
    index: usize,
    command: bool,
    shift: bool,
) -> Vec<bool> {
    if shift {
        let from = anchor.unwrap_or(index);
        let range = from.min(index)..=from.max(index);
        for (at, one) in selected.iter_mut().enumerate() {
            *one |= range.contains(&at);
        }
    } else if command {
        if let Some(one) = selected.get_mut(index) {
            *one = !*one;
        }
    } else {
        selected.fill(false);
    }
    selected
}

fn pick(window: &AppWindow, position: i32, command: bool, shift: bool) {
    let Some(index) = index_of(position) else {
        return;
    };
    let state = window.global::<QueuePick<'_>>();
    let model = window.get_detail().queued;
    let before = model.iter().map(|row| row.selected).collect();
    let after = picked(before, index_of(state.get_anchor()), index, command, shift);
    state.set_count(number(after.iter().filter(|one| **one).count()));
    for (at, selected) in after.into_iter().enumerate() {
        if let Some(row) = model.row_data(at).filter(|row| row.selected != selected) {
            model.set_row_data(at, QueuedMessage { selected, ..row });
        }
    }
    // Shift 之後再按 Shift 仍從同一則算起
    if !shift || state.get_anchor() < 0 {
        state.set_anchor(position);
    }
}

fn chosen(index: usize, row: &QueuedMessage) -> Chosen {
    Chosen { position: index.saturating_add(1), expected: Some(row.text.to_string()) }
}

/// 拖著第 `index` 則放到第 `gap` 則前面會移哪些：拖的是選取中的就整批一起
fn moving(rows: &[QueuedMessage], index: usize, gap: usize) -> (Vec<Chosen>, Option<Chosen>) {
    let together = rows.get(index).is_some_and(|row| row.selected);
    let moved = rows.iter().enumerate().filter(|(at, row)| *at == index || (together && row.selected));
    (moved.map(|(at, row)| chosen(at, row)).collect(), rows.get(gap).map(|row| chosen(gap, row)))
}

fn run(gui: &Gui, label: &str, action: impl FnOnce(&Context, &Session) -> Outcome + Send + 'static) {
    with_session(gui, label, action, |done, ()| done.refresh());
}

fn selection(window: &AppWindow) -> Vec<Chosen> {
    let rows = window.get_detail().queued;
    rows.iter().enumerate().filter(|(_, row)| row.selected).map(|(index, row)| chosen(index, &row)).collect()
}

fn dropped(gui: &Gui, index: i32, gap: i32) {
    let Some((window, (index, gap))) = gui.window.upgrade().zip(index_of(index).zip(index_of(gap))) else {
        return;
    };
    let rows: Vec<QueuedMessage> = window.get_detail().queued.iter().collect();
    let (moved, before) = moving(&rows, index, gap);
    run(gui, tr("Moving…"), move |context, one| queue::relocate(context, one, &moved, before.as_ref()));
}

fn edit(gui: &Gui, position: i32, original: String, text: String) {
    let chosen = Chosen { position: index_of(position).unwrap_or_default(), expected: Some(original) };
    with_session(
        gui,
        tr("Saving…"),
        move |context, one| queue::edit(context, one, &chosen, &text),
        |done, ()| {
            if let Some(window) = done.window.upgrade() {
                window.invoke_finish_editing();
            }
            done.refresh();
        },
    );
}

/// 展開或收成一行，記到下次開啟；收起來的時候指著哪一則就不算了
pub fn fold(gui: &Gui, collapsed: bool) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let state = window.global::<QueuePick<'_>>();
    state.set_collapsed(collapsed);
    state.set_dragging(-1);
    state.set_hovered(-1);
    state.set_shown(-1);
    inspector::layout_changed(gui);
}

pub fn bind_picking(window: &AppWindow) {
    let shown = window.as_weak();
    window.global::<QueuePick<'_>>().on_pick(move |position, command, shift| {
        if let Some(now) = shown.upgrade() {
            pick(&now, position, command, shift);
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    bind_picking(window);
    let state = window.global::<QueuePick<'_>>();
    let folding = Rc::clone(gui);
    state.on_fold(move |collapsed| fold(&folding, collapsed));
    let dropping = Rc::clone(gui);
    state.on_dropped(move |index, gap| dropped(&dropping, index, gap));
    let removing = Rc::clone(gui);
    state.on_remove_picked(move || {
        let picked = removing.window.upgrade().map_or_default(|now| selection(&now));
        run(&removing, tr("Removing…"), move |context, one| queue::remove(context, one, &picked));
    });
    let merging = Rc::clone(gui);
    state.on_merge_picked(move || {
        let picked = merging.window.upgrade().map_or_default(|now| selection(&now));
        run(&merging, tr("Merging…"), move |context, one| queue::merge(context, one, &picked));
    });
    let dismissing = Rc::clone(gui);
    window.on_unqueue(move |position, text| {
        let one = Chosen { position: index_of(position).unwrap_or_default(), expected: Some(text.to_string()) };
        run(&dismissing, tr("Removing…"), move |context, session| queue::remove(context, session, &[one]));
    });
    let interrupting = Rc::clone(gui);
    state.on_interrupt(move |position, text| {
        let one = Chosen { position: index_of(position).unwrap_or_default(), expected: Some(text.to_string()) };
        let work = move |context: &Context, session: &Session| queue::interrupt(context, session, &one);
        trust::with_session(&interrupting, tr("Sending…"), work, |done, launch| {
            announce(done, launch);
            done.refresh();
        });
    });
    let releasing = Rc::clone(gui);
    window.on_release_queue(move || {
        trust::with_session(&releasing, tr("Sending…"), queue::resume, |done, launch| {
            announce(done, launch);
            done.refresh();
        });
    });
    let editing = Rc::clone(gui);
    window.on_edit_queued(move |position, original, text| {
        edit(&editing, position, original.to_string(), text.to_string());
    });
}
