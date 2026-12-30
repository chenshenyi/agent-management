//! 快速跳轉的視窗：Cmd+K 找側欄的列、Cmd+P 找目前資料夾的檔案、Shift+Cmd+F 找對話內文。
//! 檔案與對話在背景找，結果回來時查詢沒變才放上去。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use clap::ValueEnum as _;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey};
use slint::{ComponentHandle as _, Model as _, SharedString, VecModel};

use super::super::main::events::{self, session_key};
use super::super::main::view::{list, short};
use super::super::ui::{AppWindow, DialogKind, Dialogs, Jump, JumpRow};
use super::super::{Gui, inspector, native};
use super::{close, open};
use crate::actions::Context;
use crate::actions::jump::{self, Place};
use crate::actions::session::{past, search};
use crate::model::panel::JumpTo;
use am_chat::search::Hit;
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 停止打字多久才開始找對話：要讀很多檔案
const PAUSE: Duration = Duration::from_millis(200);

/// 選了之後要去哪裡
#[derive(Debug, Clone, PartialEq, Eq)]
enum Goal {
    Place(String),
    File(PathBuf),
    Chat { id: String, directory: PathBuf, turn: usize },
}

/// 背景找到的；數字是哪一次查詢
enum Found {
    Files(u64, Result<Arc<[String]>, String>),
    Chats(u64, Vec<Hit>),
    Finished(u64, bool),
}

pub struct State {
    results: (Sender<Found>, Receiver<Found>),
    to: Cell<JumpTo>,
    generation: Cell<u64>,
    /// 打了新的字就停掉上一次的
    stop: RefCell<Arc<AtomicBool>>,
    places: RefCell<Vec<Place>>,
    /// 開著時讀一次的檔案清單與它的資料夾
    files: RefCell<(PathBuf, Arc<[String]>)>,
    goals: RefCell<Vec<Goal>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            results: mpsc::channel(),
            to: Cell::new(JumpTo::Places),
            generation: Cell::default(),
            stop: RefCell::default(),
            places: RefCell::default(),
            files: RefCell::default(),
            goals: RefCell::default(),
        }
    }
}

/// 打開；已經開著同一種就關掉，開著別的對話框時不蓋上去
pub fn show(gui: &Gui, to: JumpTo) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let kind = window.global::<Dialogs<'_>>().get_kind();
    let shown = kind == DialogKind::Jump;
    if !gui.enabled(to.plugin()) || !(shown || kind == DialogKind::None) {
        return;
    }
    if shown && gui.jump.to.get() == to {
        return close(&window);
    }
    gui.jump.to.set(to);
    let page = window.global::<Jump<'_>>();
    page.set_placeholder(
        match to {
            JumpTo::Places => tr("Go to a folder, repo, worktree or session"),
            JumpTo::Files => tr("Go to a file in this folder"),
            JumpTo::Chats => tr("Search what was said in all conversations"),
        }
        .into(),
    );
    if !shown {
        page.set_query(SharedString::new());
        open(&window, DialogKind::Jump);
    }
    clear(gui, &window);
    match to {
        JumpTo::Places => {
            let known = jump::known(&gui.context.borrow(), &gui.snapshot.borrow());
            gui.jump.places.replace(known.unwrap_or_default());
        }
        JumpTo::Files => read_files(gui, &window),
        JumpTo::Chats => {}
    }
    update(gui, &window);
}

/// 開著的那一種被移除了就關掉
pub fn leave(gui: &Gui, window: &AppWindow) {
    if window.global::<Dialogs<'_>>().get_kind() == DialogKind::Jump && !gui.enabled(gui.jump.to.get().plugin()) {
        close(window);
    }
}

fn clear(gui: &Gui, window: &AppWindow) {
    gui.jump.stop.borrow().store(true, Ordering::Relaxed);
    gui.jump.stop.replace(Arc::default());
    gui.jump.generation.set(gui.jump.generation.get().wrapping_add(1));
    gui.jump.goals.borrow_mut().clear();
    let page = window.global::<Jump<'_>>();
    page.set_hint(SharedString::new());
    page.set_selected(0);
    page.set_rows(list(Vec::new()));
}

/// 背景讀一次檔案清單，之後打字只在記憶體裡找
fn read_files(gui: &Gui, window: &AppWindow) {
    gui.jump.files.replace((PathBuf::new(), Arc::default()));
    let Some(directory) = gui.inspector.borrow().directory() else {
        window.global::<Jump<'_>>().set_hint(tr("Select a folder first").into());
        return;
    };
    gui.jump.files.borrow_mut().0.clone_from(&directory);
    window.global::<Jump<'_>>().set_hint(tr("Loading…").into());
    let sender = gui.jump.results.0.clone();
    let generation = gui.jump.generation.get();
    drop(thread::spawn(move || {
        let found = jump::list_files(&directory).map(Arc::from).map_err(|problem| problem.to_string());
        // 接收端關閉代表視窗已經關了
        sender.send(Found::Files(generation, found)).unwrap_or_default();
    }));
}

fn put(gui: &Gui, window: &AppWindow, found: Vec<(JumpRow, Goal)>) {
    let (rows, goals): (Vec<JumpRow>, Vec<Goal>) = found.into_iter().unzip();
    gui.jump.goals.replace(goals);
    let page = window.global::<Jump<'_>>();
    page.set_selected(0);
    page.set_rows(list(rows));
}

fn place(one: Place) -> (JumpRow, Goal) {
    let row =
        JumpRow { kind: one.kind.into(), title: one.title.into(), detail: one.detail.into(), ..JumpRow::default() };
    (row, Goal::Place(one.key))
}

/// 照查詢重新列；對話另外在背景找
fn update(gui: &Gui, window: &AppWindow) {
    let page = window.global::<Jump<'_>>();
    let query = page.get_query();
    let missing = |empty: bool| if empty { tr("Nothing matches.") } else { "" };
    match gui.jump.to.get() {
        JumpTo::Places => {
            let found = jump::matching(&gui.jump.places.borrow(), &query);
            page.set_hint(missing(found.is_empty()).into());
            put(gui, window, found.into_iter().map(place).collect());
        }
        JumpTo::Files => {
            let (directory, all) = gui.jump.files.borrow().clone();
            if all.is_empty() {
                return;
            }
            let found = jump::matching_files(&all, &query);
            page.set_hint(missing(found.is_empty()).into());
            let file = |path: String| {
                let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
                let row =
                    JumpRow { kind: "file".into(), title: name.into(), detail: folder.into(), ..JumpRow::default() };
                (row, Goal::File(directory.join(&path)))
            };
            put(gui, window, found.into_iter().map(file).collect());
        }
        JumpTo::Chats => {
            clear(gui, window);
            if !query.trim().is_empty() {
                page.set_hint(tr("Searching…").into());
                find_chats(gui, query.to_string());
            }
        }
    }
}

fn find_chats(gui: &Gui, query: String) {
    let stop = Arc::clone(&gui.jump.stop.borrow());
    let sender = gui.jump.results.0.clone();
    let generation = gui.jump.generation.get();
    let context = gui.context.borrow().clone();
    drop(thread::spawn(move || {
        thread::sleep(PAUSE);
        let more = search::chats(&context, &query, jump::LIMIT, &stop, |hits| {
            sender.send(Found::Chats(generation, hits)).unwrap_or_default();
        });
        sender.send(Found::Finished(generation, more)).unwrap_or_default();
    }));
}

fn chat(gui: &Gui, hit: Hit) -> (JumpRow, Goal) {
    let place = short(&gui.context.borrow(), &hit.directory);
    let who = if hit.mine { tr("You") } else { "agent" };
    let row = JumpRow {
        kind: "chat".into(),
        title: format!("{}{}{}", hit.before, hit.found, hit.after).into(),
        detail: format!("{who} · {} · {place}", hit.title).into(),
        note: past::modified_label(hit.modified).into(),
        before: hit.before.into(),
        found: hit.found.into(),
        after: hit.after.into(),
    };
    (row, Goal::Chat { id: hit.id, directory: hit.directory, turn: hit.turn })
}

/// 有背景結果就放上清單
pub fn apply_results(gui: &Gui) {
    while let Ok(found) = gui.jump.results.1.try_recv() {
        let Some(window) = gui.window.upgrade() else {
            return;
        };
        let page = window.global::<Jump<'_>>();
        let current = gui.jump.generation.get();
        match found {
            Found::Files(generation, outcome) if generation == current => match outcome {
                Ok(all) => {
                    let empty = all.is_empty();
                    gui.jump.files.borrow_mut().1 = all;
                    page.set_hint(if empty { tr("There are no files here") } else { "" }.into());
                    update(gui, &window);
                }
                Err(problem) => page.set_hint(problem.into()),
            },
            Found::Chats(generation, hits) if generation == current => {
                let (rows, goals): (Vec<_>, Vec<_>) = hits.into_iter().map(|hit| chat(gui, hit)).unzip();
                gui.jump.goals.borrow_mut().extend(goals);
                // 接在後面，正在看的位置不動
                if let Some(model) = page.get_rows().as_any().downcast_ref::<VecModel<JumpRow>>() {
                    model.extend(rows);
                }
            }
            Found::Finished(generation, more) if generation == current => {
                let hint = match (gui.jump.goals.borrow().is_empty(), more) {
                    (true, _) => tr("Nothing matches."),
                    (false, true) => tr("…too many, only the first ones are listed"),
                    (false, false) => "",
                };
                page.set_hint(hint.into());
            }
            Found::Files(..) | Found::Chats(..) | Found::Finished(..) => {}
        }
    }
}

fn go(gui: &Gui, goal: Goal) {
    match goal {
        Goal::Place(key) => {
            events::show_main(gui);
            events::reveal(gui, &key);
        }
        Goal::File(path) => inspector::show_file(gui, &path, 0),
        Goal::Chat { id, directory, turn } => {
            let known = gui.context.borrow().store.get(&id).ok().flatten().is_some();
            if known {
                return open_chat(gui, &id, turn);
            }
            // 不在側欄裡的先納入管理，跟資料夾頁的「接續」一樣
            let work = move |context: &Context| -> Outcome<String> {
                past::adopt(context, &directory, &id, None).map(|session| session.id)
            };
            gui.spawn(tr("Opening…"), work, move |done, outcome| match outcome {
                Ok(adopted) => {
                    open_chat(done, &adopted, turn);
                    done.rescan();
                }
                Err(problem) => done.say(&problem.to_string()),
            });
        }
    }
}

/// 打開一段對話並停在第幾問（從 1 起）；session 已經移除就說一聲
pub fn open_turn(gui: &Gui, id: &str, turn: usize) {
    if gui.context.borrow().store.get(id).ok().flatten().is_none() {
        return gui.say(tr("That session has been removed"));
    }
    open_chat(gui, id, turn.saturating_sub(1));
}

fn open_chat(gui: &Gui, id: &str, turn: usize) {
    events::show_main(gui);
    gui.turns.open_at(id, turn);
    events::reveal(gui, &session_key(id));
}

/// 按住 Cmd 的是哪個鍵（小寫）、有沒有按 Shift
pub fn command_key(key: &Key, physical: PhysicalKey) -> Option<(char, bool)> {
    with_command(key, physical, native::held())
}

/// 照按鍵本身的字；注音等輸入來源給的不是英文字，就照實體按鍵的位置
fn with_command(key: &Key, physical: PhysicalKey, held: ModifiersState) -> Option<(char, bool)> {
    if !held.super_key() || held.control_key() || held.alt_key() {
        return None;
    }
    let typed = match key {
        Key::Character(text) => text.chars().next().filter(char::is_ascii_graphic),
        Key::Named(_) | Key::Unidentified(_) | Key::Dead(_) => None,
    };
    let letter = typed.map(|one| one.to_ascii_lowercase()).or(match physical {
        PhysicalKey::Code(KeyCode::KeyK) => Some('k'),
        PhysicalKey::Code(KeyCode::KeyP) => Some('p'),
        PhysicalKey::Code(KeyCode::KeyF) => Some('f'),
        PhysicalKey::Code(KeyCode::KeyL) => Some('l'),
        PhysicalKey::Code(KeyCode::KeyR) => Some('r'),
        PhysicalKey::Code(KeyCode::BracketLeft) => Some('['),
        PhysicalKey::Code(KeyCode::BracketRight) => Some(']'),
        PhysicalKey::Code(_) | PhysicalKey::Unidentified(_) => None,
    })?;
    Some((letter, held.shift_key()))
}

/// 這個快捷鍵要找什麼
fn shortcut(key: &Key, physical: PhysicalKey, held: ModifiersState) -> Option<JumpTo> {
    match with_command(key, physical, held)? {
        ('k', false) => Some(JumpTo::Places),
        ('p', false) => Some(JumpTo::Files),
        ('f', true) => Some(JumpTo::Chats),
        _ => None,
    }
}

/// 處理了就回傳真，按鍵不再往下送
pub fn handle(gui: &Weak<Gui>, event: &WindowEvent) -> bool {
    let WindowEvent::KeyboardInput { event, .. } = event else {
        return false;
    };
    if event.state != ElementState::Pressed || event.repeat {
        return false;
    }
    let to = shortcut(&event.logical_key, event.physical_key, native::held());
    let Some((to, gui)) = to.zip(gui.upgrade()) else {
        return false;
    };
    show(&gui, to);
    true
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Jump<'_>>();
    on!(gui, page, on_open, |target, _shown, to| {
        // 名稱跟命令列的 `ui jump` 一樣
        if let Ok(to) = JumpTo::from_str(&to, false) {
            show(&target, to);
        }
    });
    let editing = Rc::clone(gui);
    page.on_edited(move || {
        if let Some(shown) = editing.window.upgrade() {
            update(&editing, &shown);
        }
    });
    let choosing = Rc::clone(gui);
    page.on_chosen(move |index| {
        let goal = usize::try_from(index).ok().and_then(|index| choosing.jump.goals.borrow().get(index).cloned());
        if let Some((goal, shown)) = goal.zip(choosing.window.upgrade()) {
            close(&shown);
            go(&choosing, goal);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_follow_the_letter_and_fall_back_to_the_position() {
        let key = |text: &str| Key::Character(text.into());
        let at = PhysicalKey::Code;
        let command = ModifiersState::SUPER;
        assert_eq!(shortcut(&key("k"), at(KeyCode::KeyK), command), Some(JumpTo::Places));
        assert_eq!(shortcut(&key("p"), at(KeyCode::KeyP), command), Some(JumpTo::Files));
        assert_eq!(shortcut(&key("F"), at(KeyCode::KeyF), command | ModifiersState::SHIFT), Some(JumpTo::Chats));
        // 注音：K 的位置是「ㄜ」
        assert_eq!(shortcut(&key("ㄜ"), at(KeyCode::KeyK), command), Some(JumpTo::Places));
        // Dvorak：K 的位置打出來是 t
        assert_eq!(shortcut(&key("t"), at(KeyCode::KeyK), command), None);
        assert_eq!(shortcut(&key("k"), at(KeyCode::KeyK), ModifiersState::empty()), None);
        assert_eq!(shortcut(&key("k"), at(KeyCode::KeyK), command | ModifiersState::ALT), None);
        assert_eq!(shortcut(&key("f"), at(KeyCode::KeyF), command), None);
    }
}
