//! 待處理總覽：把等著使用者的事放上側欄的數字與那一頁，點了跳過去。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::window::Window;
use slint::{ComponentHandle as _, SharedString};

use super::super::super::Gui;
use super::super::super::inspector;
use super::super::super::settings;
use super::super::super::ui::{AppWindow, Waiting, WaitingRow};
use super::super::events::{self, DIRECTORY_PREFIX};
use super::super::view::{short, sync};
use crate::actions::session::attention::{self, Entry, Kind, Watch};
use crate::model::panel::Tab;
use crate::model::session::marks;
use crate::model::settings::CLAUDE_VERSION;
use crate::system::clock::clock;
use am_core::locale::tr;
use am_core::trf;
use am_notify::Notifier;

/// 總覽是第幾個畫面（`ui/app.slint` 的 `page`）
pub const PAGE: i32 = 4;

/// 合成一則的通知的代號
const SEVERAL: &str = "several";
/// 一次超過幾件就合成一則通知
const SEPARATE: usize = 3;

#[derive(Debug, Default)]
pub struct State {
    entries: RefCell<Vec<Entry>>,
    watch: RefCell<Watch>,
    notifier: RefCell<Notifier>,
    /// Dock 圖示上現在的數字
    badge: Cell<usize>,
}

fn has_focus(window: &AppWindow) -> bool {
    window.window().with_winit_window(Window::has_focus).unwrap_or(false)
}

/// 使用者正看著選到的 session：視窗在最前面、停在主畫面
pub fn watching(window: &AppWindow) -> bool {
    window.get_page() == 0 && has_focus(window)
}

/// 換成新的清單；`sessions` 是背景算好的，核可的項目由紅點那邊跟著檔案讀
pub fn update(gui: &Gui, window: &AppWindow, sessions: Vec<Entry>) {
    let mut entries = sessions;
    if gui.enabled("approval") {
        entries.extend(gui.approvals.entries());
    }
    attention::sort(&mut entries);
    show(gui, window, &entries);
    // 核可的項目還沒讀到第一次時先不比，否則原本就在的會被當成新的
    if !gui.enabled("approval") || gui.approvals.loaded() {
        notify(gui, &entries, has_focus(window));
    }
    gui.attention.entries.replace(entries);
}

/// 新出現的跳通知，Dock 圖示的數字跟著清單
fn notify(gui: &Gui, entries: &[Entry], present: bool) {
    let state = &gui.attention;
    let enabled = gui.enabled("notify");
    let count = if enabled { attention::count(entries) } else { 0 };
    if state.badge.replace(count) != count {
        am_notify::badge(count);
    }
    let news = state.watch.borrow_mut().news(entries, present);
    let mut notifier = state.notifier.borrow_mut();
    let running = gui.last_lines.borrow().iter().any(|line| line.running > 0);
    notifier.keep_timely(enabled && running);
    if !enabled {
        return;
    }
    notifier.ask();
    if news.len() > SEPARATE {
        let title = trf!("{count} things are waiting for you", count = news.len());
        let names: Vec<&str> = news.iter().map(|one| one.title.as_str()).collect();
        return notifier.send(SEVERAL, &title, &names.join(tr(", ")));
    }
    for one in news {
        let place = one.directory.file_name().filter(|_| one.kind != Kind::SignIn);
        let detail = match place {
            Some(name) => format!("{} · {}", one.kind.label(), name.to_string_lossy()),
            None => one.kind.label().to_owned(),
        };
        notifier.send(&one.event, &one.title, &detail);
    }
}

/// 使用者點了通知：跳到那件事；已經看過而不在清單上的還是跳到那個 session，其他的打開總覽
pub fn tick(gui: &Gui) {
    let opened = gui.attention.notifier.borrow().opened();
    let Some(event) = opened else {
        return;
    };
    if let Some(entry) = find(gui, &event) {
        return open(gui, &entry);
    }
    let id = event.split(':').next().unwrap_or_default();
    let known = gui.context.borrow().store.get(id).is_ok_and(|one| one.is_some());
    if known {
        show_session(gui, id);
    } else {
        show_page(gui);
    }
}

fn show(gui: &Gui, window: &AppWindow, entries: &[Entry]) {
    let shown = window.global::<Waiting<'_>>();
    let context = gui.context.borrow();
    let rows = entries.iter().map(|one| WaitingRow {
        event: one.event.as_str().into(),
        kind: one.kind.name().into(),
        label: one.kind.label().into(),
        title: one.title.as_str().into(),
        // 登入不屬於哪個資料夾
        place: if one.kind == Kind::SignIn { SharedString::new() } else { short(&context, &one.directory) },
        time: one.at.map_or_default(clock).into(),
        seen: one.seen,
        dismissible: matches!(one.kind, Kind::Planned | Kind::Denied | Kind::Failed | Kind::Done),
    });
    sync(&shown.get_rows(), rows.collect(), PartialEq::eq, |new| shown.set_rows(new));
    shown.set_count(i32::try_from(attention::count(entries)).unwrap_or(i32::MAX));
}

fn find(gui: &Gui, event: &str) -> Option<Entry> {
    gui.attention.entries.borrow().iter().find(|one| one.event == event).cloned()
}

/// 跳到那件事：session 頁，或它的資料夾加上核可分頁
pub fn open(gui: &Gui, entry: &Entry) {
    if let Some(window) = gui.window.upgrade() {
        window.set_page(0);
    }
    if entry.kind == Kind::SignIn {
        settings::show(gui, None, Some(CLAUDE_VERSION), None, None);
    } else if entry.kind == Kind::Approval {
        events::reveal(gui, &format!("{DIRECTORY_PREFIX}{}", entry.directory.display()));
        inspector::set_tab(gui, Tab::Approval);
    } else if entry.kind == Kind::Suggested {
        events::reveal(gui, &format!("{DIRECTORY_PREFIX}{}", entry.directory.display()));
        inspector::show_comment(gui, &entry.directory, &entry.id);
    } else {
        show_session(gui, &entry.id);
    }
}

fn show_session(gui: &Gui, id: &str) {
    if let Some(window) = gui.window.upgrade() {
        window.set_page(0);
    }
    events::reveal(gui, &events::session_key(id));
}

pub fn show_page(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        window.set_page(PAGE);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let shown = window.global::<Waiting<'_>>();
    let opening = Rc::clone(gui);
    shown.on_open(move |event| {
        if let Some(entry) = find(&opening, &event) {
            open(&opening, &entry);
        }
    });
    let dismissing = Rc::clone(gui);
    shown.on_dismiss(move |event| {
        if let Some(entry) = find(&dismissing, &event) {
            let outcome = marks::mark_seen(&dismissing.context.borrow().store, &entry.id);
            events::report(&dismissing, outcome);
        }
    });
    let clearing = Rc::clone(gui);
    shown.on_dismiss_all(move || {
        let outcome = attention::mark_all_seen(&clearing.context.borrow());
        events::report(&clearing, outcome);
    });
}
