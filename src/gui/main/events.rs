//! 視窗事件 → `actions/`。

use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::main::conversation::quote;
use super::super::settings;
use super::super::ui::{AppWindow, Attach};
use super::super::{Gui, dialogs, inspector};
use crate::actions::session::Launch;
use crate::actions::session::open;
use crate::actions::{Context, session, worktree};
use crate::model::session::Session;
use crate::model::session::State;
use crate::model::workspace::tree::Item;
use am_core::problem::{Outcome, Problem};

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

/// 選到的 session 的紀錄
pub fn selected_session(gui: &Gui) -> Option<Session> {
    let selected = gui.selected.borrow().clone();
    let id = selected.strip_prefix("session:")?;
    gui.context.borrow().store.get(id).ok().flatten()
}

/// 對選到的 session 做一件事（背景執行）
fn with_session<T: Send + 'static>(
    gui: &Gui,
    label: &str,
    action: impl FnOnce(&Context, &Session) -> Outcome<T> + Send + 'static,
    then: impl FnOnce(&Gui, T) + Send + 'static,
) -> bool {
    let selected = gui.selected.borrow().clone();
    let work = move |context: &Context| {
        let key = |one: &Session| Item::Session { id: one.id.clone(), state: State::Idle }.key();
        let found = context.store.list()?.into_iter().find(|one| key(one) == selected);
        let found = found.ok_or_else(|| Problem::Refused("這個 session 已經不在了".to_owned()))?;
        action(context, &found)
    };
    gui.spawn(label, work, move |done, outcome| {
        if let Some(value) = report(done, outcome) {
            then(done, value);
        }
    })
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
pub fn start(gui: &Gui, title: &str, prompt: &str, terminal: bool) {
    let path = match selected_directory(gui) {
        Ok(path) => path,
        Err(problem) => return gui.say(&problem.to_string()),
    };
    let (title, prompt) = (title.to_owned(), prompt.to_owned());
    let parent = gui.selected.borrow().clone();
    let files = gui.attachments.borrow().clone();
    let work = move |context: &Context| {
        let created = session::create(context, &path, &title, &prompt)?;
        let launch = if terminal {
            Some(session::view(context, &created, &prompt, &files)?)
        } else if prompt.trim().is_empty() {
            // 只建立；任務之後在 session 頁交代
            None
        } else {
            Some(session::dispatch(context, &created, &prompt, &files)?)
        };
        Ok((created, launch))
    };
    gui.spawn("開啟中…", work, move |done, outcome: Outcome<_>| {
        if let Some((created, launch)) = report(done, outcome) {
            // 收合中的上層要打開，新的 session 才看得到
            done.collapsed.borrow_mut().remove(&parent);
            done.clear_attachments();
            done.select(&Item::Session { id: created.id, state: State::Idle }.key());
            if let Some(launch) = launch {
                announce(done, launch);
            }
        }
    });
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
            let spot = worktree::Spot::Under(parent.clone());
            worktree::place(&gui.context.borrow(), &gui.snapshot.borrow(), &selected_directory(gui)?, spot)
        })
    };
    report(gui, outcome);
    gui.fill_form();
}

fn send(gui: &Gui, prompt: &str) {
    let prompt = quote::with_quotes(gui, prompt);
    let files = gui.attachments.borrow().clone();
    let Some(id) = selected_session(gui).map(|one| one.id) else {
        return;
    };
    let started = with_session(
        gui,
        "送出中…",
        move |context, one| {
            if prompt.is_empty() {
                session::queue::resume(context, one)
            } else {
                session::dispatch(context, one, &prompt, &files)
            }
        },
        |done, launch| {
            done.clear_attachments();
            if let Some(window) = done.window.upgrade() {
                window.invoke_sent();
            }
            announce(done, launch);
        },
    );
    if started && let Some(window) = gui.window.upgrade() {
        window.set_sending(id.into());
    }
}

fn unqueue(gui: &Gui, position: i32) {
    let position = usize::try_from(position).unwrap_or_default();
    with_session(gui, "移除中…", move |context, one| session::queue::remove(context, one, position), |_, ()| ());
}

fn edit_queued(gui: &Gui, position: i32, original: String, text: String) {
    let position = usize::try_from(position).unwrap_or_default();
    with_session(
        gui,
        "儲存中…",
        move |context, one| session::queue::edit(context, one, position, Some(&original), &text),
        |done, ()| {
            if let Some(window) = done.window.upgrade() {
                window.invoke_finish_editing();
            }
            done.refresh();
        },
    );
}

/// 改這個 session 的模型或 effort：只寫一個小檔，直接在這裡做，不顯示「儲存中」（會讓畫面抖動）；失敗才說原因
fn choose(gui: &Gui, model: Option<&str>, effort: Option<&str>) {
    let Some(found) = selected_session(gui) else {
        return;
    };
    let outcome = session::set_options(&gui.context.borrow(), &found, model, effort);
    if let Err(problem) = &outcome {
        gui.say(&problem.to_string());
    }
    gui.refresh();
}

/// 回答背景執行的權限確認
fn decide(gui: &Gui, request: String, allow: bool) {
    with_session(
        gui,
        "回覆中…",
        move |context, one| session::approval::answer(context, &one.id, Some(&request), allow),
        |_, ()| (),
    );
}

pub fn remove_session(gui: &Gui) {
    with_session(gui, "移除中…", session::remove, |done, ()| done.select(""));
}

/// 單擊展開、雙擊收合：直接指定要展開還是收合，不切換
fn expand(gui: &Gui, key: &str, open: bool) {
    {
        let mut collapsed = gui.collapsed.borrow_mut();
        if open {
            collapsed.remove(key);
        } else {
            collapsed.insert(key.to_owned());
        }
    }
    gui.refresh();
}

pub fn toggle(gui: &Gui, key: &str) {
    {
        let mut collapsed = gui.collapsed.borrow_mut();
        if !collapsed.remove(key) {
            collapsed.insert(key.to_owned());
        }
    }
    gui.refresh();
}

/// 側欄右鍵選單的動作：先選到那一列，再做跟按鈕一樣的事
fn row_action(gui: &Gui, key: &str, name: &str) {
    gui.select_now(key);
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    match name {
        "new-worktree" => window.invoke_new_worktree(),
        "remove-worktree" => window.invoke_remove_worktree(),
        "rename" => dialogs::open_rename(gui, &window),
        "open-folder" => inspector::open_folder(gui),
        "copy-path" => inspector::copy_folder_path(gui),
        "remove-root" => remove_root(gui),
        // 快照刪了救不回，跟標題列的「移除」一樣先確認
        "remove-session" => window.invoke_remove(),
        _ => {}
    }
}

/// 附件：選檔案、移除
fn bind_attachments(window: &AppWindow, gui: &Rc<Gui>) {
    let attach = window.global::<Attach<'_>>();
    let picking = Rc::clone(gui);
    attach.on_pick(move || {
        let Some(files) = rfd::FileDialog::new().set_title("附加檔案或圖片").pick_files() else {
            return;
        };
        {
            let mut found = picking.attachments.borrow_mut();
            for file in files {
                if !found.contains(&file) {
                    found.push(file);
                }
            }
        }
        picking.show_attachments();
    });
    let removing = Rc::clone(gui);
    attach.on_remove(move |index| {
        if let Ok(index) = usize::try_from(index) {
            let mut found = removing.attachments.borrow_mut();
            if index < found.len() {
                found.remove(index);
            }
        }
        removing.show_attachments();
    });
}

/// 排隊中的訊息：拿掉、改
fn bind_queue(window: &AppWindow, gui: &Rc<Gui>) {
    let removing = Rc::clone(gui);
    window.on_unqueue(move |position| unqueue(&removing, position));
    let editing = Rc::clone(gui);
    window.on_edit_queued(move |position, original, text| {
        edit_queued(&editing, position, original.to_string(), text.to_string());
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    macro_rules! on {
        ($event:ident, |$target:ident $(, $argument:ident)*| $body:expr) => {{
            let $target = Rc::clone(gui);
            window.$event(move |$($argument),*| $body);
        }};
    }
    on!(on_select, |target, key| {
        if let Some(shown) = target.window.upgrade() {
            // 設定頁開著時，點資料夾或 repo 是換成改它的設定
            if shown.get_page() == 1 {
                if let Some(path) = key.strip_prefix(DIRECTORY_PREFIX) {
                    settings::select(&target, Some(PathBuf::from(path)));
                }
                return;
            }
            shown.set_page(0);
        }
        target.select(&key);
    });
    on!(on_filter_changed, |target| target.refresh());
    bind_attachments(window, gui);
    on!(on_row_action, |target, key, name| row_action(&target, &key, &name));
    on!(on_expand, |target, key, open| expand(&target, &key, open));
    on!(on_add_root, |target| add_root(&target));
    on!(on_rescan, |target| target.rescan());
    on!(on_open_session, |target| {
        if let Some(shown) = target.window.upgrade() {
            dialogs::open_new_session(&target, &shown);
        }
    });
    on!(on_open_terminal, |target| inspector::open_terminal(&target));
    on!(on_set_parent, |target, index| set_parent(&target, index));
    on!(on_open, |target| {
        with_session(&target, "開啟中…", |context, one| open::open(context, one, true), |_, ()| ());
    });
    on!(on_stop, |target| {
        with_session(&target, "停止中…", open::stop, |_, ()| ());
    });
    on!(on_send, |target, prompt| {
        target.turns.go(None);
        send(&target, &prompt);
    });
    bind_queue(window, gui);
    on!(on_decide, |target, request, allow| decide(&target, request.to_string(), allow));
    on!(on_choose_model, |target, name| choose(&target, Some(name.as_str()), None));
    on!(on_choose_effort, |target, name| choose(&target, None, Some(name.as_str())));
    on!(on_remove, |target| {
        let Some(shown) = target.window.upgrade() else {
            return;
        };
        let title = selected_session(&target).map_or_default(|one| one.title);
        let body = format!(
            "移除「{title}」的紀錄？每次送出訊息前的快照一起刪除，救不回來。工作目錄與 Claude Code 的對話不動，之後可以從歷史 session 再接續。"
        );
        dialogs::ask_confirm(
            &target,
            &shown,
            ["移除 session 紀錄", &body, "", "移除"],
            dialogs::Confirm::RemoveSession,
        );
    });
}
