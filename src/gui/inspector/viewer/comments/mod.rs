//! 檔案畫面的逐行意見：點行號選一段、寫下來，顯示在那一行底下；底部的清單一次送出。

mod rows;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use slint::{ComponentHandle as _, Model as _, SharedString};

use self::rows::{Spot, card, insert, said, side, spots};
use super::{Content, Source, open as open_view, render};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::remark::{self, Origin};
use crate::actions::remote::review;
use crate::gui::Gui;
use crate::gui::addons::tab;
use crate::gui::addons::tabs::changes::SUBMIT;
use crate::gui::dialogs::trust;
use crate::gui::main::events::selected_session;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, CommentRow, Comments, DialogKind, ViewRow};
use crate::model::remark::{Place, Remark, State as Progress};
use crate::model::review::Version;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trn;
use am_forge::board::feedback::Comment;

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
    /// 看 MR 時別人在這一版的程式碼上的留言
    others: Vec<Comment>,
    /// 看的是哪個 MR、這裡的 agent 改不改得了；打開時算一次
    agent: Option<(Version, bool)>,
    picked: Option<Picked>,
    /// 正在改的那一則
    editing: Option<String>,
    /// 開始寫的時候在哪個 repo；寫到一半換去看別的 repo，仍存回原本的
    home: Option<Origin>,
    /// 上次讀的是什麼；沒變就不重讀
    read: Option<Read>,
}

/// 決定意見與留言內容的東西：看的是哪裡、兩個 plugin 在不在用、兩個檔案的修改時間
#[derive(Debug, PartialEq, Eq)]
struct Read {
    origin: Origin,
    plugins: [bool; 2],
    files: [Option<SystemTime>; 2],
}

impl Read {
    fn now(gui: &Gui, origin: &Origin) -> Self {
        let local = &gui.context.borrow().local;
        let modified = |file: PathBuf| fs::metadata(file).and_then(|one| one.modified()).ok();
        Self {
            origin: origin.clone(),
            plugins: ["comments", review::PLUGIN].map(|one| gui.enabled(one)),
            files: [local.remarks_file(), local.reviews_file()].map(modified),
        }
    }
}

/// 只看一個檔案時它的路徑（相對 repo）；commit 有好幾個檔案，看標頭
fn single(source: Option<&Source>, target: Option<&Target>) -> Option<String> {
    match source? {
        Source::File(file) => {
            let inside = file.strip_prefix(remark::root(target?)).ok()?;
            Some(inside.to_string_lossy().into_owned())
        }
        Source::Diff { path, .. } | Source::CommitFile { path, .. } => Some(path.clone()),
        Source::Commit { .. } | Source::Task { .. } => None,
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
    let others = state.others.iter().filter_map(|one| {
        let number = usize::try_from(one.line?).ok()?;
        Some(((one.path.clone(), one.removed, number), said(one)))
    });
    let cards: Vec<(Spot, Vec<ViewRow>)> = others.chain(cards).collect();
    let (rows, at) = insert(rows, single, &cards, at);
    mark(window, state, &rows, single);
    (rows, at)
}

fn target(gui: &Gui) -> Option<Target> {
    gui.inspector.borrow().target.clone()
}

/// 現在畫面上的東西的意見寫在哪裡
fn origin(gui: &Gui) -> Option<Origin> {
    let version = gui.inspector.borrow().viewing.as_ref().and_then(Source::version).cloned();
    Some(Origin { target: target(gui)?, version })
}

/// 看 MR 時別人的留言；開著舊的一版時不放，行號對不上
fn others(gui: &Gui, version: Option<&Version>) -> Vec<Comment> {
    let Some(version) = version.filter(|_| gui.enabled(review::PLUGIN)) else {
        return Vec::new();
    };
    let found = gui.context.borrow().reviews.load().unwrap_or_default().requests.remove(&version.request);
    let mut all = found.filter(|one| one.head == version.head).map_or_default(|one| one.comments);
    all.retain(|one| one.line.is_some());
    all
}

/// 換了看的東西時更新底部清單的出口
fn exits(gui: &Gui, origin: &Origin) {
    let known = gui.inspector.borrow().comments.agent.clone();
    if known.as_ref().map(|(version, _)| version) == origin.version.as_ref() {
        return;
    }
    let ready = remark::takes_agent(&gui.context.borrow(), origin);
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Comments<'_>>();
        page.set_reviewing(origin.version.is_some());
        page.set_to_agent(ready);
    }
    gui.inspector.borrow_mut().comments.agent = origin.version.clone().map(|version| (version, ready));
}

/// 重讀這個 repo 的意見；有變才重排
pub fn reload(gui: &Gui) {
    // 還不知道資料夾在哪個 repo 時意見算在資料夾上，會讀錯份
    let Some(origin) = origin(gui).filter(|_| !gui.inspector.borrow().resolving()) else {
        return;
    };
    exits(gui, &origin);
    let now = Read::now(gui, &origin);
    if gui.inspector.borrow().comments.read.as_ref() == Some(&now) {
        return;
    }
    gui.inspector.borrow_mut().comments.read = Some(now);
    let others = others(gui, origin.version.as_ref());
    // 移除 plugin 之後畫面上的卡片也要收掉
    let kept = gui.enabled("comments").then(|| remark::list(&gui.context.borrow(), &origin).ok());
    let all = kept.flatten().unwrap_or_default();
    let same = |one: &State| (&one.all, &one.others) == (&all, &others);
    if same(&gui.inspector.borrow().comments) {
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
    {
        let comments = &mut gui.inspector.borrow_mut().comments;
        comments.all = all;
        comments.others = others;
    }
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
    let version = state.viewing.as_ref().and_then(Source::version).cloned();
    state.comments.home = state.target.clone().map(|target| Origin { target, version });
    // 原本在改別則：那則的文字不能變成新的一則
    if state.comments.editing.take().is_some() {
        page.set_draft(SharedString::new());
    }
    page.set_writing(true);
    mark(&window, &state.comments, &rows, single);
}

/// 做一件馬上好的事，再重讀；做不到就說原因
fn act(gui: &Gui, origin: Option<Origin>, work: impl FnOnce(&Context, &Origin) -> Outcome) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    let outcome = work(&gui.context.borrow(), &origin);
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
        (Some(id), _) => act(gui, home, |context, origin| remark::edit(context, origin, &id, body)),
        (None, Some(place)) => act(gui, home, |context, origin| remark::add(context, origin, place, body).map(drop)),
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
    let home = origin(gui);
    {
        let mut state = gui.inspector.borrow_mut();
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
    if let Some(origin) = origin(gui) {
        show_from(gui, &origin, id);
    }
}

/// 同 `show`，在指定的 repo 裡：剛切過去時畫面的還沒換好
pub fn show_in(gui: &Gui, directory: &Path, id: &str) {
    match Target::open(directory) {
        Ok(target) => show_from(gui, &target.into(), id),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

fn show_from(gui: &Gui, origin: &Origin, id: &str) {
    let all = remark::list(&gui.context.borrow(), origin).unwrap_or_default();
    let Some(one) = all.into_iter().find(|one| one.id == id) else {
        return;
    };
    let line = remark::current(origin, &one.place).unwrap_or(one.place.line);
    let line = i32::try_from(line).unwrap_or_default();
    if let Some(version) = origin.version.clone() {
        let line = if one.place.removed { 0 } else { line };
        let source = Source::CommitFile { hash: version.commit.clone(), path: one.place.path, version: Some(version) };
        return open_view(gui, source, line);
    }
    if one.place.removed {
        return open_view(gui, Source::Diff { path: one.place.path, staged: false }, 0);
    }
    let file = remark::root(&origin.target).join(&one.place.path);
    open_view(gui, Source::File(file), line);
}

/// 選到的 session 在同一個 repo 裡就給它，否則給 repo 最上面的
fn receiver(gui: &Gui, top: &Path) -> Option<String> {
    selected_session(gui).filter(|one| one.directory.starts_with(top)).map(|one| one.id)
}

fn deliver(gui: &Gui, label: &str, work: impl FnOnce(&Context, &Origin) -> Outcome<String> + Send + 'static) {
    let Some(origin) = origin(gui) else {
        return;
    };
    let work = move |context: &Context| work(context, &origin);
    gui.spawn(label, work, told);
}

fn told(gui: &Gui, outcome: Outcome<String>) {
    gui.say(&outcome.unwrap_or_else(|problem| problem.to_string()));
    reload(gui);
    gui.refresh();
}

/// 全部送給 agent
fn send(gui: &Gui) {
    let Some(origin) = origin(gui) else {
        return;
    };
    let top = remark::root(&origin.target).to_path_buf();
    let to = receiver(gui, &top);
    let id = to.clone();
    let wanted = move |context: &Context| trust::before_delivering(context, &top, id.as_deref());
    let work = move |context: &Context| remark::send(context, &origin, &[], to.as_deref());
    trust::spawn(gui, tr("Sending to the agent…"), DialogKind::None, wanted, work, told);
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
        act(&resolving, origin(&resolving), |context, origin| remark::resolve(context, origin, &id, resolved));
    });
    let removing = Rc::clone(gui);
    page.on_remove(move |id| {
        act(&removing, origin(&removing), |context, origin| remark::remove(context, origin, &id));
    });
    let clearing = Rc::clone(gui);
    page.on_clear(move || {
        act(&clearing, origin(&clearing), |context, origin| remark::clear(context, origin).map(drop));
    });
    let deciding = Rc::clone(gui);
    page.on_decide(move |id, keep| {
        let only: Vec<String> = Some(id.to_string()).filter(|id| !id.is_empty()).into_iter().collect();
        act(&deciding, origin(&deciding), |context, origin| {
            let decide = if keep { remark::accept } else { remark::dismiss };
            decide(context, origin, &only).map(drop)
        });
    });
    let opening = Rc::clone(gui);
    page.on_open_web(move |url| {
        if let Err(problem) = inspect::open_url(&url) {
            opening.say(&problem.to_string());
        }
    });
    let sending = Rc::clone(gui);
    page.on_send(move || send(&sending));
    let reviewing = Rc::clone(gui);
    page.on_review(move || {
        let version = origin(&reviewing).and_then(|one| one.version);
        if let Some(version) = version {
            // 結論與總評在「改動」分頁寫
            return tab::jump(&reviewing, "snapshots", format!("{SUBMIT}{}", version.request));
        }
        deliver(&reviewing, tr("Looking for the MR…"), |context, origin| {
            let count = remark::review(context, &origin.target, &[])?;
            Ok(trn!(count = count, "Put {count} comment in Approvals" | "Put {count} comments in Approvals"))
        });
    });
}
