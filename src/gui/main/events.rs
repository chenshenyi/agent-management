//! 視窗事件 → `actions/`。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::main::conversation::{goal, quote};
use super::super::main::marks as marks_menu;
use super::super::settings;
use super::super::ui::{AppWindow, Attach, DialogKind};
use super::super::{Gui, dialogs, inspector, refer as refer_menu, terminal, web};
use crate::actions::claude::commands;
use crate::actions::conversation::modes::{self, Change};
use crate::actions::conversation::{plan, refer};
use crate::actions::session::Launch;
use crate::actions::session::approval::Verdict;
use crate::actions::session::open;
use crate::actions::session::past::delete::What;
use crate::actions::web::opened as open_pages;
use crate::actions::{Context, conversation, session, worktree};
use crate::model::session::Session;
use crate::model::session::State;
use crate::model::session::marks;
use crate::model::workspace::tree::{self, Item};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

pub const DIRECTORY_PREFIX: &str = "dir:";

pub fn session_key(id: &str) -> String {
    Item::Session { id: id.to_owned(), state: State::Idle }.key()
}

/// 回到主畫面（從設定、檔案、用量…）
pub fn show_main(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        window.set_page(0);
    }
}

/// 選到一列，收合中的上層都打開，側欄才看得到它
pub fn reveal(gui: &Gui, key: &str) {
    let ancestors = {
        let context = gui.context.borrow();
        let sessions =
            context.store.list().unwrap_or_default().into_iter().map(|one| (one, State::Idle)).collect::<Vec<_>>();
        let workspace = context.workspace.load().unwrap_or_default();
        let opened = open_pages(&context).unwrap_or_default();
        tree::ancestors(&tree::lines(&gui.snapshot.borrow(), &workspace, &sessions, &opened, &BTreeSet::new()), key)
    };
    gui.collapsed.borrow_mut().retain(|one| !ancestors.contains(one));
    gui.select_now(key);
}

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
    path.map(PathBuf::from).ok_or_else(|| Problem::Refused(tr("Select a folder first").to_owned()))
}

/// 選到的 session 的紀錄
pub fn selected_session(gui: &Gui) -> Option<Session> {
    let selected = gui.selected.borrow().clone();
    let id = selected.strip_prefix("session:")?;
    gui.context.borrow().store.get(id).ok().flatten()
}

/// `key` 那一列的 session
pub fn find_session(context: &Context, key: &str) -> Outcome<Session> {
    let found = key.strip_prefix("session:").map(|id| context.store.get(id)).transpose()?.flatten();
    found.ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))
}

/// 對選到的 session 做一件事（背景執行）；會送東西給 claude 的用 `dialogs::trust::with_session`
pub fn with_session<T: Send + 'static>(
    gui: &Gui,
    label: &str,
    action: impl FnOnce(&Context, &Session) -> Outcome<T> + Send + 'static,
    then: impl FnOnce(&Gui, T) + Send + 'static,
) -> bool {
    let selected = gui.selected.borrow().clone();
    let work = move |context: &Context| action(context, &find_session(context, &selected)?);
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

/// 開新 session；`terminal` 為真直接開終端機，否則交給背景。資料夾沒信任過就先問，只建立的不問
pub fn start(gui: &Gui, title: &str, prompt: &str, terminal: bool) {
    let path = match selected_directory(gui) {
        Ok(path) => path,
        Err(problem) => return gui.say(&problem.to_string()),
    };
    let (title, prompt) = (title.to_owned(), prompt.to_owned());
    let parent = gui.selected.borrow().clone();
    let files = gui.attachments.borrow().clone();
    let references = quote::references(gui);
    let typed = terminal || !prompt.trim().is_empty() || !references.is_empty();
    let (starting, directory) = (typed, path.clone());
    let wanted = move |context: &Context| {
        let question = starting.then(|| session::trust::before_starting(context, &directory)).flatten()?;
        Some((directory, question, String::new()))
    };
    let work = move |context: &Context| {
        if !terminal {
            commands::check(&prompt)?;
        }
        let (quoted, label) = refer::compose(context, &path, &prompt, &references)?;
        let named = if prompt.trim().is_empty() { label.unwrap_or_default() } else { prompt };
        let created = session::create(context, &path, &title, &named)?;
        let launch = if terminal {
            Some(session::view(context, &created, &quoted, &files)?)
        } else if quoted.trim().is_empty() {
            // 只建立；任務之後在 session 頁交代
            None
        } else {
            Some(session::dispatch(context, &created, &quoted, &files)?)
        };
        Ok((created, launch))
    };
    dialogs::trust::spawn(gui, tr("Opening…"), DialogKind::Session, wanted, work, move |done, outcome| {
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

pub fn announce(gui: &Gui, launch: Launch) {
    if launch == Launch::Untrusted {
        gui.say(tr("This folder is not trusted in Claude Code yet, so it opens in a terminal. Once you trust it, sessions run in the background."));
    }
}

fn set_parent(gui: &Gui, index: i32) {
    let outcome = {
        let parents = gui.parents.borrow();
        let parent = usize::try_from(index).ok().and_then(|index| parents.get(index));
        parent.ok_or_else(|| Problem::Refused(tr("Select the parent worktree first").to_owned())).and_then(|parent| {
            let spot = worktree::Spot::Under(parent.clone());
            worktree::place(&gui.context.borrow(), &gui.snapshot.borrow(), &selected_directory(gui)?, spot)
        })
    };
    report(gui, outcome);
    gui.fill_form();
}

fn send(gui: &Gui, prompt: &str) {
    let prompt = quote::with_quotes(gui, prompt);
    let references = quote::references(gui);
    let files = gui.attachments.borrow().clone();
    let condition = goal::wanted(gui);
    let Some(id) = selected_session(gui).map(|one| one.id) else {
        return;
    };
    let started = dialogs::trust::with_session(
        gui,
        tr("Sending…"),
        move |context, one| {
            // 送出當下重讀引用的內容；讀不到就整則不送，標籤與打的字都留著
            let prompt = refer::compose(context, &one.directory, &prompt, &references)?.0;
            match condition {
                Some(condition) => conversation::goal::set(context, one, &condition, &prompt, &files),
                None if prompt.is_empty() => session::queue::resume(context, one),
                None => session::dispatch(context, one, &prompt, &files),
            }
        },
        |done, launch| {
            done.clear_attachments();
            if let Some(window) = done.window.upgrade() {
                goal::reset(&window);
                window.invoke_sent();
            }
            announce(done, launch);
        },
    );
    if started && let Some(window) = gui.window.upgrade() {
        window.set_sending(id.into());
    }
}

/// 改這個 session 的模型、effort、權限模式或輸出風格：只寫一個小檔，直接在這裡做，不顯示「儲存中」（會讓畫面抖動）；失敗才說原因
fn choose(gui: &Gui, change: Change<'_>) {
    let Some(found) = selected_session(gui) else {
        return;
    };
    let outcome = modes::set(&gui.context.borrow(), &found, change);
    if let Err(problem) = &outcome {
        gui.say(&problem.to_string());
    }
    gui.refresh();
}

/// 回答背景執行的權限確認
fn decide(gui: &Gui, request: String, allow: bool, rule: String) {
    with_session(
        gui,
        tr("Replying…"),
        move |context, one| {
            let verdict = match (allow, rule.as_str()) {
                (false, _) => Verdict::Deny,
                (true, "") => Verdict::Once,
                (true, rule) => Verdict::Always(rule),
            };
            session::approval::answer(context, &one.id, Some(&request), verdict)
        },
        |_, ()| (),
    );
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

fn mute(gui: &Gui, on: bool) {
    if let Some(session) = selected_session(gui) {
        let outcome = marks::set_quiet(&gui.context.borrow().store, &session.id, on);
        report(gui, outcome);
    }
}

/// 整段對話存成 markdown；存哪裡由使用者選（蓋掉舊檔也由存檔對話框問過）
fn export(gui: &Gui) {
    let Some(session) = selected_session(gui) else {
        return;
    };
    let dialog = rfd::FileDialog::new().set_title(tr("Save conversation as Markdown…"));
    let chosen = dialog.set_file_name(conversation::export::file_name(&session)).save_file();
    if let Some(path) = chosen {
        with_session(
            gui,
            tr("Saving…"),
            move |context, one| conversation::export::save(context, one, &path, true),
            |_, _| (),
        );
    }
}

/// 側欄右鍵選單的動作：先選到那一列，再做跟按鈕一樣的事
fn row_action(gui: &Gui, key: &str, name: &str) {
    // 加到目前的對話，不換選取
    if name == refer_menu::MENU {
        return refer_menu::add(gui, key, &refer_menu::label_of(gui, key));
    }
    if let Some(id) = key.strip_prefix(tree::PAGE_PREFIX) {
        return web::row_action(gui, id, name);
    }
    if let Some(id) = key.strip_prefix(tree::TERMINAL_PREFIX) {
        return terminal::row_action(gui, id, name);
    }
    gui.select_now(key);
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    match name {
        "new-worktree" => window.invoke_new_worktree(),
        "note" | "clear-note" | "note-unread" | "status" => marks_menu::row_action(gui, &window, key, name),
        "remove-worktree" => window.invoke_remove_worktree(),
        "restack" => dialogs::worktree::restack(gui),
        "clean-worktrees" => {
            dialogs::clean::start(gui, &window, key.strip_prefix(DIRECTORY_PREFIX).map(PathBuf::from));
        }
        "rename" => dialogs::open_rename(gui, &window),
        "mute" | "unmute" => mute(gui, name == "mute"),
        "open-folder" => inspector::open_folder(gui),
        "copy-path" => inspector::copy_folder_path(gui),
        "remove-root" => remove_root(gui),
        "export" => export(gui),
        "branch" => dialogs::conversation::branch::show(gui, &window),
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
        let Some(files) = rfd::FileDialog::new().set_title(tr("Attach files or images")).pick_files() else {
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

/// 接一個視窗事件
macro_rules! on {
    ($window:ident, $gui:ident, $event:ident, |$target:ident $(, $argument:ident)*| $body:expr) => {{
        let $target = Rc::clone($gui);
        $window.$event(move |$($argument),*| $body);
    }};
}

/// 回答 agent 與改這個 session 的選擇
fn bind_answers(window: &AppWindow, gui: &Rc<Gui>) {
    on!(window, gui, on_decide, |target, request, allow, rule| decide(
        &target,
        request.to_string(),
        allow,
        rule.to_string()
    ));
    on!(window, gui, on_approve_plan, |target| {
        dialogs::trust::with_session(&target, tr("Sending…"), plan::approve, announce);
    });
    on!(window, gui, on_choose, |target, what, value| {
        let (value, none) = (Some(value.as_str()), Change::default());
        let change = match what.as_str() {
            "model" => Change { model: value, ..none },
            "effort" => Change { effort: value, ..none },
            "mode" => Change { mode: value, ..none },
            _ => Change { style: value, ..none },
        };
        choose(&target, change);
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    bind_answers(window, gui);
    on!(window, gui, on_select, |target, key| {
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
        marks_menu::seen(&target, &key);
        target.select(&key);
    });
    on!(window, gui, on_filter_changed, |target| target.refresh());
    bind_attachments(window, gui);
    on!(window, gui, on_row_action, |target, key, name| row_action(&target, &key, &name));
    on!(window, gui, on_expand, |target, key, open| expand(&target, &key, open));
    on!(window, gui, on_add_root, |target| add_root(&target));
    on!(window, gui, on_rescan, |target| target.rescan());
    on!(window, gui, on_open_session, |target| {
        if let Some(shown) = target.window.upgrade() {
            dialogs::open_new_session(&target, &shown);
        }
    });
    on!(window, gui, on_open_terminal, |target| inspector::open_terminal(&target));
    on!(window, gui, on_set_parent, |target, index| set_parent(&target, index));
    on!(window, gui, on_open, |target| {
        dialogs::trust::open_terminal(&target);
    });
    on!(window, gui, on_stop, |target| {
        with_session(&target, tr("Stopping…"), open::stop, |_, ()| ());
    });
    on!(window, gui, on_send, |target, prompt| {
        target.turns.go(None);
        send(&target, &prompt);
    });
    on!(window, gui, on_remove, |target| {
        if let Some(found) = selected_session(&target) {
            dialogs::delete::ask(&target, What::Records, vec![found.id]);
        }
    });
}
