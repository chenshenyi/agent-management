//! 檔案畫面的逐行意見：點行號選一段、寫下來，顯示在那一行底下；底部的清單一次送出。

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::super::Gui;
use super::super::super::main::events::selected_session;
use super::super::super::main::view::list;
use super::super::super::ui::{AppWindow, CommentRow, Comments, ViewRow};
use super::{Content, Source, open as open_view, render};
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remark;
use crate::model::remark::{Place, Remark, State as Progress};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trn;
use am_diff::{Kind, Line};

/// 卡片一行放得下的寬度（以程式碼的欄計）與最多幾行
const CARD_COLUMNS: usize = 60;
const CARD_LINES: usize = 8;
const FILE_ROW: i32 = 4;
const CARD_ROW: i32 = 6;

/// 選到的一段
#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    path: String,
    removed: bool,
    /// 第一次點的那一行；按住 Shift 再點時不動
    anchor: usize,
    other: usize,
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

/// `path` 在 `lines` 裡、改動之後（或被刪掉）的行
fn side<'lines>(lines: &'lines [Line], single: Option<&str>, path: &str, removed: bool) -> Vec<(usize, &'lines str)> {
    let mut current = single;
    let mut found = Vec::new();
    for line in lines {
        if line.kind == Kind::File {
            current = Some(&line.text);
        }
        let number = if removed { line.old.filter(|_| line.kind == Kind::Removed) } else { line.new };
        if current == Some(path)
            && let Some(number) = number
        {
            found.push((number, line.text.as_str()));
        }
    }
    found
}

/// 折行之後要幾行才放得下
fn height(body: &str) -> usize {
    let lines = body.lines().map(|line| {
        let columns: usize = line.chars().map(|one| if one.is_ascii() { 1 } else { 2 }).sum();
        columns.div_ceil(CARD_COLUMNS).max(1)
    });
    lines.sum::<usize>().clamp(1, CARD_LINES)
}

fn card(one: &Remark) -> ViewRow {
    ViewRow {
        kind: CARD_ROW,
        edge: i32::try_from(height(&one.body)).unwrap_or(1),
        path: one.id.as_str().into(),
        text: one.body.as_str().into(),
        open: one.state == Progress::Sent,
        ..ViewRow::default()
    }
}

/// 在畫面上的一行：哪個檔案、是不是被刪掉的、行號
type Spot = (String, bool, usize);

/// 每一列是哪一行；折行的後半段跟著前一列，不是程式碼的列是 `None`
fn spots(rows: &[ViewRow], single: Option<&str>) -> Vec<Option<Spot>> {
    let mut path = single.map(str::to_owned);
    let mut last: Option<Spot> = None;
    rows.iter()
        .map(|row| {
            if row.kind == FILE_ROW {
                path = Some(row.path.to_string());
            }
            if row.kind > 2 {
                last = None;
                return None;
            }
            let removed = row.kind == 2;
            let number = if removed { &row.old } else { &row.new };
            if let Ok(number) = number.parse() {
                last = path.clone().map(|path| (path, removed, number));
            }
            last.clone()
        })
        .collect()
}

/// 把卡片插到各自那一行底下；`at` 是要捲到的列，跟著往下移
fn insert(
    rows: Vec<ViewRow>,
    single: Option<&str>,
    cards: &[(Spot, ViewRow)],
    at: Option<usize>,
) -> (Vec<ViewRow>, Option<usize>) {
    if cards.is_empty() {
        return (rows, at);
    }
    let spots = spots(&rows, single);
    let mut placed = Vec::with_capacity(rows.len().saturating_add(cards.len()));
    let mut moved = at;
    for (index, row) in rows.into_iter().enumerate() {
        if at == Some(index) {
            moved = Some(placed.len());
        }
        placed.push(row);
        let here = spots.get(index).and_then(Option::as_ref);
        let ends = spots.get(index.saturating_add(1)).and_then(Option::as_ref) != here;
        if let Some(spot) = here.filter(|_| ends) {
            placed.extend(cards.iter().filter(|(wanted, _)| wanted == spot).map(|(_, card)| card.clone()));
        }
    }
    (placed, moved)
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
    let cards: Vec<(Spot, ViewRow)> = state
        .all
        .iter()
        .filter(|one| one.state != Progress::Resolved)
        .filter_map(|one| {
            let place = &one.place;
            let first = place.find(&side(&content.lines, single, &place.path, place.removed))?;
            let last = first.saturating_add(place.code.len().saturating_sub(1));
            Some(((place.path.clone(), place.removed, last), card(one)))
        })
        .collect();
    let (rows, at) = insert(rows, single, &cards, at);
    let page = window.global::<Comments<'_>>();
    let (from, to) = state.picked.as_ref().map_or((None, None), |picked| {
        let (first, last) = picked.range();
        let all = spots(&rows, single);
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
    (rows, at)
}

/// 選到的那一段的內容；中間隔著沒顯示的行時不能當一段
fn picked_place(lines: &[Line], single: Option<&str>, picked: &Picked) -> Option<Place> {
    let (first, last) = picked.range();
    let code: Vec<String> = side(lines, single, &picked.path, picked.removed)
        .into_iter()
        .filter(|(number, _)| (first..=last).contains(number))
        .map(|(_, text)| text.to_owned())
        .collect();
    let whole = code.len() == last.saturating_sub(first).saturating_add(1);
    whole.then(|| Place { path: picked.path.clone(), removed: picked.removed, line: first, code })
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
        let rows = all.iter().map(|one| CommentRow {
            id: one.id.as_str().into(),
            place: one.place.label().into(),
            body: one.body.lines().collect::<Vec<_>>().join(" ").into(),
            state: match one.state {
                Progress::Open => 0,
                Progress::Sent => 1,
                Progress::Resolved => 2,
            },
            label: one.state.label().into(),
        });
        page.set_rows(list(rows.collect()));
    }
    gui.inspector.borrow_mut().comments.all = all;
    render(gui);
}

/// 收起輸入區
pub fn cancel(gui: &Gui) {
    {
        let comments = &mut gui.inspector.borrow_mut().comments;
        comments.picked = None;
        comments.editing = None;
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
    let label = {
        let mut state = gui.inspector.borrow_mut();
        let single = single(state.viewing.as_ref(), state.target.as_ref());
        let Some((path, removed, number)) = spots(&rows, single.as_deref()).into_iter().nth(row).flatten() else {
            drop(state);
            return gui.say(tr("Comments are kept per repo; this file is outside of it"));
        };
        let anchor = state.comments.picked.as_ref().filter(|one| extend && one.path == path && one.removed == removed);
        let anchor = anchor.map_or(number, |one| one.anchor);
        let picked = Picked { path, removed, anchor, other: number };
        let (first, last) = picked.range();
        let place = Place { path: picked.path.clone(), removed, line: first, code: Vec::new() };
        state.comments.picked = Some(picked);
        state.comments.editing = None;
        if first == last { place.label() } else { format!("{}-{last}", place.label()) }
    };
    let page = window.global::<Comments<'_>>();
    page.set_at(label.into());
    page.set_writing(true);
    render(gui);
}

/// 做一件馬上好的事，再重讀；做不到就說原因
fn act(gui: &Gui, work: impl FnOnce(&Context, &Target) -> Outcome) -> bool {
    let Some(target) = target(gui) else {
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
    let (editing, place) = {
        let state = gui.inspector.borrow();
        let single = single(state.viewing.as_ref(), state.target.as_ref());
        let picked = state.comments.picked.as_ref();
        let place = picked.and_then(|one| picked_place(&state.view.lines, single.as_deref(), one));
        (state.comments.editing.clone(), place)
    };
    let done = match (editing, place) {
        (Some(id), _) => act(gui, |context, target| remark::edit(context, target, &id, body)),
        (None, Some(place)) => act(gui, |context, target| remark::add(context, target, place, body).map(drop)),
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
    gui.inspector.borrow_mut().comments.editing = Some(one.id.clone());
    let page = window.global::<Comments<'_>>();
    page.set_at(one.place.label().into());
    page.set_draft(one.body.into());
    page.set_writing(true);
}

/// 打開那個檔案、捲到現在的位置；刪掉的行看 diff
fn show(gui: &Gui, id: &str) {
    let found = gui.inspector.borrow().comments.all.iter().find(|one| one.id == id).cloned();
    let Some((one, target)) = found.zip(target(gui)) else {
        return;
    };
    if one.place.removed {
        return open_view(gui, Source::Diff { path: one.place.path, staged: false }, 0);
    }
    let line = remark::current(&target, &one.place).unwrap_or(one.place.line);
    let file = remark::root(&target).join(&one.place.path);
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
        act(&resolving, |context, target| remark::resolve(context, target, &id, resolved));
    });
    let removing = Rc::clone(gui);
    page.on_remove(move |id| {
        act(&removing, |context, target| remark::remove(context, target, &id));
    });
    let clearing = Rc::clone(gui);
    page.on_clear(move || {
        act(&clearing, |context, target| remark::clear(context, target).map(drop));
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

#[cfg(test)]
mod tests {
    use super::{CARD_ROW, Picked, ViewRow, height, insert, picked_place};
    use am_diff::parse;

    fn row(old: &str, new: &str, kind: i32) -> ViewRow {
        ViewRow { old: old.into(), new: new.into(), kind, ..ViewRow::default() }
    }

    #[test]
    fn a_card_goes_below_the_last_piece_of_its_line() {
        let rows =
            vec![row("", "", 3), row("1", "1", 0), row("2", "", 2), row("", "2", 1), row("", "", 1), row("3", "3", 0)];
        let card = |id: &str| ViewRow { kind: CARD_ROW, path: id.into(), ..ViewRow::default() };
        let at = |removed: bool| ("a.rs".to_owned(), removed, 2);
        let cards = [(at(false), card("new")), (at(true), card("old"))];
        let (placed, moved) = insert(rows, Some("a.rs"), &cards, Some(5));
        let shown: Vec<&str> = placed.iter().map(|one| one.path.as_str()).collect();
        assert_eq!(shown, ["", "", "", "old", "", "", "new", ""]);
        assert_eq!(moved, Some(7));
    }

    #[test]
    fn a_range_takes_the_code_of_one_side_only() {
        let lines = parse("@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -9 +9 @@\n z\n");
        let picked =
            |removed: bool, anchor: usize, other: usize| Picked { path: "f".to_owned(), removed, anchor, other };
        let code = |one: Picked| picked_place(&lines, Some("f"), &one).map(|place| (place.line, place.code.join(",")));
        assert_eq!(code(picked(false, 3, 1)), Some((1, "a,B,c".to_owned())));
        assert_eq!(code(picked(true, 2, 2)), Some((2, "b".to_owned())));
        // 中間有沒顯示的行
        assert_eq!(code(picked(false, 3, 9)), None);
    }

    #[test]
    fn long_text_gets_more_lines_up_to_a_limit() {
        assert_eq!([height("a"), height("a\nb"), height(&"字".repeat(61)), height(&"x\n".repeat(50))], [1, 2, 3, 8]);
    }
}
