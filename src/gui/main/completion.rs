//! session 輸入框的 `/` 指令與 `@` 檔案補完：清單在背景查，查到時畫面上的查詢沒變才放上去。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::{self, Formatter};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::events::selected_session;
use super::view::list;
use crate::actions::claude::commands::{self, Command};
use crate::gui::Gui;
use crate::gui::ui::{AppWindow, Completion, Insert};
use am_chat::completion::{Kind, Trigger, apply, detect, rank};
use am_core::locale::tr;
use am_explorer::files;

/// 背景查到的結果
enum Found {
    /// 第幾批問的、哪個資料夾、結果
    Commands(u64, PathBuf, Result<Vec<Command>, String>),
    Files(u64, Vec<String>),
}

#[derive(Debug)]
pub struct State {
    results: (Sender<Found>, Receiver<Found>),
    /// 問過的資料夾；問不到的原因只留到清單收起來，下次再問
    commands: RefCell<HashMap<PathBuf, Result<Vec<Command>, String>>>,
    asking: RefCell<Vec<PathBuf>>,
    /// 清掉記著的清單時換一批，之前問的才回來就不要了
    batch: Cell<u64>,
    current: RefCell<Option<(Trigger, PathBuf)>>,
    generation: Cell<u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            results: mpsc::channel(),
            commands: RefCell::default(),
            asking: RefCell::default(),
            batch: Cell::default(),
            current: RefCell::default(),
            generation: Cell::default(),
        }
    }
}

impl State {
    /// 信任了資料夾、改了設定或裝了 plugin 之後，指令清單可能不一樣了
    pub fn forget(&self) {
        self.batch.set(self.batch.get().wrapping_add(1));
        self.commands.borrow_mut().clear();
        self.asking.borrow_mut().clear();
    }

    /// 記下問到的清單；問的時候還是舊的那一批就不要
    fn learn(&self, batch: u64, directory: &Path, found: Result<Vec<Command>, String>) -> bool {
        if batch != self.batch.get() {
            return false;
        }
        self.asking.borrow_mut().retain(|one| one != directory);
        self.commands.borrow_mut().insert(directory.to_path_buf(), found);
        true
    }

    /// 問不到的下次再問
    fn drop_failures(&self) {
        self.commands.borrow_mut().retain(|_, found| found.is_ok());
    }
}

impl fmt::Debug for Found {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Found")
    }
}

fn show(gui: &Gui, heading: &str, items: Vec<String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Completion<'_>>();
    page.set_selected(0);
    page.set_heading(heading.into());
    page.set_items(list(items.into_iter().map(SharedString::from).collect()));
}

fn close(gui: &Gui) {
    gui.completion.drop_failures();
    gui.completion.current.replace(None);
    gui.completion.generation.set(gui.completion.generation.get().wrapping_add(1));
    show(gui, "", Vec::new());
}

fn show_commands(gui: &Gui, trigger: &Trigger, directory: &PathBuf) {
    match gui.completion.commands.borrow().get(directory) {
        None => show(gui, tr("Looking up commands…"), Vec::new()),
        Some(Err(reason)) => show(gui, reason, Vec::new()),
        Some(Ok(all)) => {
            let usable = all.iter().filter(|one| one.inline || !trigger.inline).map(|one| one.name.clone());
            let found = rank(&usable.collect::<Vec<_>>(), &trigger.query);
            let heading = match (found.is_empty(), trigger.inline) {
                (true, _) => tr("No matching commands"),
                (false, false) => tr("Commands"),
                (false, true) => tr("Skills the agent can use"),
            };
            show(gui, heading, found);
        }
    }
}

fn update(gui: &Gui, text: &str, cursor: i32) {
    if !gui.context.borrow().enabled("completion") {
        return close(gui);
    }
    let trigger = usize::try_from(cursor).ok().and_then(|cursor| detect(text, cursor));
    let Some((trigger, session)) = trigger.zip(selected_session(gui)) else {
        return close(gui);
    };
    let directory = session.directory;
    let generation = gui.completion.generation.get().wrapping_add(1);
    gui.completion.generation.set(generation);
    gui.completion.current.replace(Some((trigger.clone(), directory.clone())));
    let sender = gui.completion.results.0.clone();
    match trigger.kind {
        Kind::Command => {
            let known = gui.completion.commands.borrow().contains_key(&directory);
            if !known && !gui.completion.asking.borrow().contains(&directory) {
                gui.completion.asking.borrow_mut().push(directory.clone());
                let context = gui.context.borrow().clone();
                let (asked, batch) = (directory.clone(), gui.completion.batch.get());
                drop(thread::spawn(move || {
                    let found = commands::list(&context, &asked);
                    // 接收端關閉代表視窗已經關了
                    sender.send(Found::Commands(batch, asked, found)).unwrap_or_default();
                }));
            }
            show_commands(gui, &trigger, &directory);
        }
        Kind::File => {
            drop(thread::spawn(move || {
                let (mut found, _) = files::find(&directory, &trigger.query);
                found.sort_unstable();
                sender.send(Found::Files(generation, rank(&found, &trigger.query))).unwrap_or_default();
            }));
        }
    }
}

/// 有查詢結果就放上清單
pub fn apply_results(gui: &Gui) {
    while let Ok(found) = gui.completion.results.1.try_recv() {
        match found {
            Found::Files(generation, files) if generation == gui.completion.generation.get() => {
                show(gui, if files.is_empty() { tr("No matching files") } else { tr("Files") }, files);
            }
            Found::Commands(batch, directory, list) => {
                let current = gui.completion.current.borrow().clone();
                if gui.completion.learn(batch, &directory, list)
                    && let Some((trigger, wanted)) = current
                    && trigger.kind == Kind::Command
                    && wanted == directory
                {
                    show_commands(gui, &trigger, &directory);
                }
            }
            Found::Files(..) => {}
        }
    }
}

fn pick(gui: &Gui, index: i32, text: &str, cursor: i32) -> Insert {
    let position = usize::try_from(cursor).unwrap_or_default();
    let choice = gui.window.upgrade().and_then(|window| {
        let items = window.global::<Completion<'_>>().get_items();
        usize::try_from(index).ok().and_then(|index| items.row_data(index))
    });
    let trigger = detect(text, position);
    let (replaced, end) = match (choice, trigger) {
        (Some(choice), Some(trigger)) => apply(text, position, &trigger, &choice),
        _ => (text.to_owned(), position),
    };
    close(gui);
    Insert { text: replaced.into(), cursor: i32::try_from(end).unwrap_or_default() }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Completion<'_>>();
    let updating = Rc::clone(gui);
    page.on_update(move |text, cursor| update(&updating, &text, cursor));
    let picking = Rc::clone(gui);
    page.on_pick(move |index, text, cursor| pick(&picking, index, &text, cursor));
    let closing = Rc::clone(gui);
    page.on_close(move || close(&closing));
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Command, State};

    #[test]
    fn a_failure_or_an_outdated_command_list_is_asked_again() {
        let (state, folder) = (State::default(), Path::new("/w"));
        let known = || state.commands.borrow().contains_key(folder);
        assert!(state.learn(0, folder, Err("claude does not run".to_owned())) && known());
        state.drop_failures();
        assert!(!known());
        assert!(state.learn(0, folder, Ok(vec![Command { name: "compact".to_owned(), inline: false }])));
        state.drop_failures();
        assert!(known(), "問到的留著");
        // 信任資料夾之前問的，信任之後才回來
        state.asking.borrow_mut().push(folder.to_path_buf());
        state.forget();
        assert!(!known() && state.asking.borrow().is_empty());
        assert!(!state.learn(0, folder, Ok(Vec::new())) && !known());
    }
}
