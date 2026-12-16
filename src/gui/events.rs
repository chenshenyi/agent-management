//! 視窗事件 → `actions/`。

use std::path::PathBuf;
use std::rc::Rc;

use super::Gui;
use super::ui::AppWindow;
use crate::actions::session::Launch;
use crate::actions::{Context, open, session, worktree};
use crate::model::session::{Session, State};
use crate::model::workspace::tree::Item;
use crate::system::problem::{Outcome, Problem};

pub const DIRECTORY_PREFIX: &str = "dir:";

/// 顯示動作的結果（失敗原因），回傳成功時的值
pub fn report<T>(gui: &Gui, outcome: Outcome<T>) -> Option<T> {
    let message = outcome.as_ref().err().map_or_else(String::new, ToString::to_string);
    gui.say(&message);
    gui.refresh();
    outcome.ok()
}

/// 選到的資料夾、repo 或 worktree
pub fn selected_directory(gui: &Gui) -> Outcome<PathBuf> {
    let selected = gui.selected.borrow();
    let path = selected.strip_prefix(DIRECTORY_PREFIX);
    path.map(PathBuf::from).ok_or_else(|| Problem::Refused("先選一個資料夾".to_owned()))
}

fn with_session<T>(gui: &Gui, action: impl FnOnce(&Context, &Session) -> Outcome<T>) -> Option<T> {
    let selected = gui.selected.borrow().clone();
    let found = gui.context.borrow().store.list().and_then(|all| {
        let key = |one: &Session| Item::Session { id: one.id.clone(), state: State::Idle }.key();
        all.into_iter()
            .find(|one| key(one) == selected)
            .ok_or_else(|| Problem::Refused("這個 session 已經不在了".to_owned()))
    });
    report(gui, found.and_then(|one| action(&gui.context.borrow(), &one)))
}

/// 做完會改變樹的動作：成功就重新掃描
fn change_tree<T>(gui: &Gui, outcome: Outcome<T>) -> Option<T> {
    let done = report(gui, outcome);
    if done.is_some() {
        gui.rescan();
    }
    done
}

fn add_root(gui: &Gui) {
    if let Some(path) = rfd::FileDialog::new().pick_folder() {
        change_tree(gui, worktree::add_root(&gui.context.borrow(), &path));
    }
}

fn remove_root(gui: &Gui) {
    let outcome = selected_directory(gui).and_then(|path| worktree::remove_root(&gui.context.borrow(), &path));
    if change_tree(gui, outcome).is_some() {
        gui.select("");
    }
}

/// 開新 session；`terminal` 為真直接開終端機，否則交給背景（沒信任過時一樣開終端機）
fn start(gui: &Gui, title: &str, prompt: &str, terminal: bool) {
    let outcome = selected_directory(gui).and_then(|path| {
        let context = gui.context.borrow();
        let created = session::create(&context, &path, title, prompt)?;
        let launch = if terminal {
            session::view(&context, &created, prompt)?
        } else {
            session::dispatch(&context, &created, prompt)?
        };
        Ok((created, launch))
    });
    if let Some((created, launch)) = report(gui, outcome) {
        // 收合中的上層要打開，新的 session 才看得到
        gui.collapsed.borrow_mut().remove(gui.selected.borrow().as_str());
        gui.select(&Item::Session { id: created.id, state: State::Idle }.key());
        announce(gui, launch);
    }
}

fn announce(gui: &Gui, launch: Launch) {
    if launch == Launch::Untrusted {
        gui.say("這個資料夾還沒在 Claude Code 信任過，改在終端機開啟。信任之後就會在背景執行。");
    }
}

fn set_parent(gui: &Gui, index: i32) {
    let outcome = {
        let parents = gui.parents.borrow();
        let parent = usize::try_from(index).ok().and_then(|index| parents.get(index));
        parent.ok_or_else(|| Problem::Refused("先選父 worktree".to_owned())).and_then(|parent| {
            worktree::set_parent(&gui.context.borrow(), &selected_directory(gui)?, parent.as_deref())
        })
    };
    report(gui, outcome);
    gui.fill_form();
}

fn remove_worktree(gui: &Gui) {
    let outcome = selected_directory(gui).and_then(|path| worktree::remove(&gui.context.borrow(), &path, true, false));
    if change_tree(gui, outcome).is_some() {
        gui.select("");
    }
}

fn send(gui: &Gui, prompt: &str) {
    if let Some(launch) = with_session(gui, |context, one| session::dispatch(context, one, prompt))
        && let Some(window) = gui.window.upgrade()
    {
        window.invoke_sent();
        announce(gui, launch);
    }
}

fn remove_session(gui: &Gui) {
    if with_session(gui, session::remove).is_some() {
        gui.select("");
    }
}

fn toggle(gui: &Gui, key: &str) {
    {
        let mut collapsed = gui.collapsed.borrow_mut();
        if !collapsed.remove(key) {
            collapsed.insert(key.to_owned());
        }
    }
    gui.refresh();
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    macro_rules! on {
        ($event:ident, |$target:ident $(, $argument:ident)*| $body:expr) => {{
            let $target = Rc::clone(gui);
            window.$event(move |$($argument),*| $body);
        }};
    }
    on!(on_select, |target, key| target.select(&key));
    on!(on_toggle, |target, key| toggle(&target, &key));
    on!(on_add_root, |target| add_root(&target));
    on!(on_rescan, |target| target.rescan());
    on!(on_remove_root, |target| remove_root(&target));
    on!(on_launch, |target, title, prompt| start(&target, &title, &prompt, false));
    on!(on_view_in_terminal, |target, title, prompt| start(&target, &title, &prompt, true));
    on!(on_open_folder, |target| {
        let outcome = selected_directory(&target).and_then(|path| open::folder(&target.context.borrow(), &path));
        report(&target, outcome);
    });
    on!(on_set_parent, |target, index| set_parent(&target, index));
    on!(on_remove_worktree, |target| remove_worktree(&target));
    on!(on_open, |target| {
        with_session(&target, |context, one| open::open(context, one, true));
    });
    on!(on_stop, |target| {
        with_session(&target, open::stop);
    });
    on!(on_send, |target, prompt| send(&target, &prompt));
    on!(on_remove, |target| remove_session(&target));
}
