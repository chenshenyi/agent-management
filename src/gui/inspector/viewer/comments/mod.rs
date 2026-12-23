//! 檔案畫面的逐行意見：點行號選一段、寫下來，顯示在那一行底下；底部的清單一次送出。

mod rows;

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use self::rows::{Spot, card, insert, side, spots};
use super::{Content, Source, open as open_view, render};
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remark;
use crate::gui::Gui;
use crate::gui::main::events::selected_session;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, CommentRow, Comments, ViewRow};
use crate::model::remark::{Place, Remark, State as Progress};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trn;

/// 選到的一段
#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    path: String,
    removed: bool,
    /// 第一次點的那一行；按住 Shift 再點時不動
    anchor: usize,
    other: usize,
    /// 選的當下就取好：之後換了畫面還存得了。隔著沒顯示的行時是 `None`
    place: Option<Place>,
}

impl Picked {
    fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.other), self.anchor.max(self.other))
    }
}

#[derive(Debug, Default)]
pub struct State {
    all: Vec<Remark>,
    picked: Option<Picked>,
    /// 正在改的那一則
    editing: Option<String>,
    /// 開始寫的時候在哪個 repo；寫到一半換去看別的 repo，仍存回原本的
    home: Option<Target>,
}

/// 只看一個檔案時它的路徑（相對 repo）；commit 有好幾個檔案，看標頭
fn single(source: Option<&Source>, target: Option<&Target>) -> Option<String> {
    match source? {
        Source::File(file) => {
            let inside = file.strip_prefix(remark::root(target?)).ok()?;
            Some(inside.to_string_lossy().into_owned())
        }
        Source::Diff { path, .. } | Source::CommitFile { path, .. } => Some(path.clone()),
        Source::Commit(_) => None,
    }
}

/// 標出選到的那一段在第幾列
fn mark(window: &AppWindow, state: &State, rows: &[ViewRow], single: Option<&str>) {
    let page = window.global::<Comments<'_>>();
    let (from, to) = state.picked.as_ref().map_or((None, None), |picked| {
        let (first, last) = picked.range();
        let all = spots(rows, single);
        let inside = |spot: &Option<Spot>| {
            spot.as_ref().is_some_and(|(path, removed, number)| {
                *path == picked.path && *removed == picked.removed && (first..=last).contains(number)
            })
        };
        (all.iter().position(inside), all.iter().rposition(inside))
    });
    let index = |row: Option<usize>| row.and_then(|row| i32::try_from(row).ok()).unwrap_or(-1);
    page.set_from_row(index(from));
    page.set_to_row(index(to));
}

/// 排好的列加上意見；選到的那一段也重算它在第幾列
pub fn decorate(
    window: &AppWindow,
    state: &State,
    content: &Content,
    source: Option<&Source>,
    target: Option<&Target>,
    (rows, at): (Vec<ViewRow>, Option<usize>),
) -> (Vec<ViewRow>, Option<usize>) {
    let single = single(source, target);
    let single = single.as_deref();
    let cards: Vec<(Spot, Vec<ViewRow>)> = state
        .all
        .iter()
        .filter(|one| one.state != Progress::Resolved)
        .filter_map(|one| {
            let place = &one.place;
            let first = place.find(&side(&content.lines, single, &place.path, place.removed))?.line;
            let last = first.saturating_add(place.code.len().saturating_sub(1));
            Some(((place.path.clone(), place.removed, last), card(one)))
        })
        .collect();
    let (rows, at) = insert(rows, single, &cards, at);
    mark(window, state, &rows, single);
    (rows, at)
}

fn target(gui: &Gui) -> Option<Target> {
    gui.inspector.borrow().target.clone()
}

/// 重讀這個 repo 的意見；有變才重排
pub fn reload(gui: &Gui) {
    let Some(target) = target(gui) else {
        return;
    };
    // 移除 plugin 之後畫面上的卡片也要收掉
    let kept = gui.enabled("comments").then(|| remark::list(&gui.context.borrow(), &target).ok());
    let all = kept.flatten().unwrap_or_default();
    if gui.inspector.borrow().comments.all == all {
        return;
    }
    let count =
        |state: Progress| i32::try_from(all.iter().filter(|one| one.state == state).count()).unwrap_or(i32::MAX);
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Comments<'_>>();
        page.set_waiting(count(Progress::Open));
        page.set_resolved(count(Progress::Resolved));
        page.set_suggested(count(Progress::Suggested));
        let rows = all.iter().map(|one| CommentRow {
            id: one.id.as_str().into(),
            place: one.place.label().into(),
            body: one.body.lines().collect::<Vec<_>>().join(" ").into(),
            state: match one.state {
                Progress::Open => 0,
                Progress::Sent => 1,
                Progress::Resolved => 2,
                Progress::Suggested => 3,
            },
            label: one.state.label().into(),
        });
        page.set_rows(list(rows.collect()));
    }
    gui.inspector.borrow_mut().comments.all = all;
    render(gui);
}

/// 清單展開，或收成一行
pub fn fold(gui: &Gui, collapsed: bool) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Comments<'_>>().set_collapsed(collapsed);
    }
}

/// 收起輸入區
fn cancel(gui: &Gui) {
    {
        let comments = &mut gui.inspector.borrow_mut().comments;
        comments.picked = None;
        comments.editing = None;
        comments.home = None;
    }
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Comments<'_>>();
        page.set_writing(false);
        page.set_draft(SharedString::new());
        page.set_from_row(-1);
        page.set_to_row(-1);
    }
}

fn pick(gui: &Gui, row: usize, extend: bool) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let rows: Vec<ViewRow> = window.global::<super::Inspector<'_>>().get_view_lines().iter().collect();
    let page = window.global::<Comments<'_>>();
    let mut state = gui.inspector.borrow_mut();
    let single = single(state.viewing.as_ref(), state.target.as_ref());
    let single = single.as_deref();
    let Some((path, removed, number)) = spots(&rows, single).into_iter().nth(row).flatten() else {
        drop(state);
        return gui.say(tr("Comments are kept per repo; this file is outside of it"));
    };
    let anchor = state.comments.picked.as_ref().filter(|one| extend && one.path == path && one.removed == removed);
    let anchor = anchor.map_or(number, |one| one.anchor);
    let mut picked = Picked { path, removed, anchor, other: number, place: None };
    let (first, last) = picked.range();
    picked.place =
        Place::take(&side(&state.view.lines, single, &picked.path, removed), &picked.path, removed, (first, last));
    let range = if first == last { first.to_string() } else { format!("{first}-{last}") };
    page.set_at(format!("{}:{range}", picked.path).into());
    state.comments.picked = Some(picked);
    let home = state.target.clone();
    state.comments.home = home;
    // 原本在改別則：那則的文字不能變成新的一則
    if state.comments.editing.take().is_some() {
        page.set_draft(SharedString::new());
    }
    page.set_writing(true);
    mark(&window, &state.comments, &rows, single);
}

/// 做一件馬上好的事，再重讀；做不到就說原因
fn act(gui: &Gui, target: Option<Target>, work: impl FnOnce(&Context, &Target) -> Outcome) -> bool {
    let Some(target) = target else {
        return false;
    };
    let outcome = work(&gui.context.borrow(), &target);
    if let Err(problem) = &outcome {
        gui.say(&problem.to_string());
    }
    reload(gui);
    outcome.is_ok()
}

fn save(gui: &Gui, body: &str) {
    let (editing, picked, home) = {
        let comments = &gui.inspector.borrow().comments;
        (comments.editing.clone(), comments.picked.clone(), comments.home.clone())
    };
    let place = picked.and_then(|one| one.place);
    let done = match (editing, place) {
        (Some(id), _) => act(gui, home, |context, target| remark::edit(context, target, &id, body)),
        (None, Some(place)) => act(gui, home, |context, target| remark::add(context, target, place, body).map(drop)),
        (None, None) => {
            gui.say(tr("Pick lines that are next to each other"));
            false
        }
    };
    if done {
        cancel(gui);
    }
}

fn edit(gui: &Gui, id: &str) {
    let found = gui.inspector.borrow().comments.all.iter().find(|one| one.id == id).cloned();
    let Some((one, window)) = found.zip(gui.window.upgrade()) else {
        return;
    };
    cancel(gui);
    {
        let mut state = gui.inspector.borrow_mut();
        let home = state.target.clone();
        state.comments.home = home;
        state.comments.editing = Some(one.id.clone());
    }
    let page = window.global::<Comments<'_>>();
    page.set_at(one.place.label().into());
    page.set_draft(one.body.into());
    page.set_writing(true);
}

/// 打開那個檔案、捲到現在的位置；刪掉的行看 diff
fn show(gui: &Gui, id: &str) {
    if let Some(target) = target(gui) {
        show_from(gui, &target, id);
    }
}

/// 同 `show`，在指定的 repo 裡：剛切過去時畫面的還沒換好
pub fn show_in(gui: &Gui, directory: &Path, id: &str) {
    match Target::open(directory) {
        Ok(target) => show_from(gui, &target, id),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

fn show_from(gui: &Gui, target: &Target, id: &str) {
    let all = remark::list(&gui.context.borrow(), target).unwrap_or_default();
    let Some(one) = all.into_iter().find(|one| one.id == id) else {
        return;
    };
    if one.place.removed {
        return open_view(gui, Source::Diff { path: one.place.path, staged: false }, 0);
    }
    let line = remark::current(target, &one.place).unwrap_or(one.place.line);
    let file = remark::root(target).join(&one.place.path);
    open_view(gui, Source::File(file), i32::try_from(line).unwrap_or_default());
}

/// 選到的 session 在同一個 repo 裡就給它，否則給 repo 最上面的
fn receiver(gui: &Gui, top: &Path) -> Option<String> {
    selected_session(gui).filter(|one| one.directory.starts_with(top)).map(|one| one.id)
}

fn deliver(gui: &Gui, label: &str, work: impl FnOnce(&Context, &Target) -> Outcome<String> + Send + 'static) {
    let Some(target) = target(gui) else {
        return;
    };
    let work = move |context: &Context| work(context, &target);
    gui.spawn(label, work, |done, outcome| {
        done.say(&outcome.unwrap_or_else(|problem| problem.to_string()));
        reload(done);
        done.refresh();
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Comments<'_>>();
    let picking = Rc::clone(gui);
    page.on_pick(move |row, extend| {
        if let Ok(row) = usize::try_from(row) {
            pick(&picking, row, extend);
        }
    });
    let saving = Rc::clone(gui);
    page.on_save(move |body| save(&saving, &body));
    let canceling = Rc::clone(gui);
    page.on_cancel(move || cancel(&canceling));
    let showing = Rc::clone(gui);
    page.on_show(move |id| show(&showing, &id));
    let editing = Rc::clone(gui);
    page.on_edit(move |id| edit(&editing, &id));
    let resolving = Rc::clone(gui);
    page.on_resolve(move |id, resolved| {
        act(&resolving, target(&resolving), |context, target| remark::resolve(context, target, &id, resolved));
    });
    let removing = Rc::clone(gui);
    page.on_remove(move |id| {
        act(&removing, target(&removing), |context, target| remark::remove(context, target, &id));
    });
    let clearing = Rc::clone(gui);
    page.on_clear(move || {
        act(&clearing, target(&clearing), |context, target| remark::clear(context, target).map(drop));
    });
    let deciding = Rc::clone(gui);
    page.on_decide(move |id, keep| {
        let only: Vec<String> = Some(id.to_string()).filter(|id| !id.is_empty()).into_iter().collect();
        act(&deciding, target(&deciding), |context, target| {
            let decide = if keep { remark::accept } else { remark::dismiss };
            decide(context, target, &only).map(drop)
        });
    });
    let sending = Rc::clone(gui);
    page.on_send(move || {
        let to = target(&sending).and_then(|target| receiver(&sending, remark::root(&target)));
        deliver(&sending, tr("Sending to the agent…"), move |context, target| {
            remark::send(context, target, &[], to.as_deref())
        });
    });
    let reviewing = Rc::clone(gui);
    page.on_review(move || {
        deliver(&reviewing, tr("Looking for the MR…"), |context, target| {
            let count = remark::review(context, target, &[])?;
            Ok(trn!(count = count, "Put {count} comment in Approvals" | "Put {count} comments in Approvals"))
        });
    });
}
