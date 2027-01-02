//! 視窗從打開到關掉：建立狀態、接上事件、跑到關閉。

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak as RcWeak};
use std::sync::{Arc, mpsc};
use std::thread;

use slint::{ComponentHandle as _, PlatformError};

use super::chrome::said::{self, Tone};
use super::main::conversation::reply;
use super::main::monitors::attention;
use super::main::{completion, external};
use super::ui::AppWindow;
use super::{
    Gui, addons, chrome, dialogs, highlight, inspector, keys, locale, main, menus, refer, restart, settings, terminal,
    theme, tick, web,
};
use crate::actions::{Context, plugins};
use crate::model::panel::Panel;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::cache;

fn open() -> Result<AppWindow, PlatformError> {
    chrome::select_backend()?;
    let window = AppWindow::new()?;
    locale::install()?;
    menus::install(&window);
    chrome::bind(&window);
    chrome::align(&window);
    Ok(window)
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    chrome::quit::bind(window, gui);
    said::bind(window, gui);
    menus::bind(window, gui);
    keys::bind(window, gui);
    refer::bind(window, gui);
    main::bind(window, gui);
    addons::bind(window, gui);
    dialogs::bind(window, gui);
    settings::bind(window, gui);
    inspector::bind(window, gui);
    web::bind(window, gui);
    terminal::bind(window, gui);
}

pub fn run(context: Context, problem: Option<Problem>) -> Outcome {
    let failed = |error: PlatformError| Problem::Fatal(trf!("Could not open the window: {error}", error));
    let window = open().map_err(failed)?;
    plugins::hold(&context);
    let gui = build(context, &window)?;
    start(&window, &gui, problem);
    let _ticking = tick::start(&gui);
    menus::bar::install(&gui);
    window.run().map_err(failed)?;
    finish(&gui, &window)
}

pub fn build(context: Context, window: &AppWindow) -> Outcome<Rc<Gui>> {
    let panel = Panel::new(&context.local.state());
    let window_lock = panel.claim()?;
    let addons = addons::State::new(&context);
    Ok(Rc::new_cyclic(|me| Gui {
        context: RefCell::new(context),
        window: window.as_weak(),
        selected: RefCell::default(),
        collapsed: RefCell::default(),
        snapshot: RefCell::default(),
        parents: RefCell::default(),
        dialog: RefCell::default(),
        inspector: RefCell::default(),
        history: RefCell::default(),
        scanned: mpsc::channel(),
        ticks: Cell::default(),
        jobs: mpsc::channel(),
        frames: mpsc::channel(),
        refreshing: Cell::default(),
        stale: Cell::default(),
        started: Cell::default(),
        spent: Cell::default(),
        working: Cell::default(),
        taking_over: Cell::default(),
        typed: Cell::default(),
        pending_selection: Cell::default(),
        attachments: RefCell::default(),
        quotes: RefCell::default(),
        talked: RefCell::default(),
        me: RcWeak::clone(me),
        usage: Arc::default(),
        approvals: Arc::default(),
        attention: attention::State::default(),
        completion: completion::State::default(),
        jump: dialogs::jump::State::default(),
        settings_target: RefCell::default(),
        addons,
        scan: settings::scan::State::default(),
        claude: settings::claude::State::default(),
        reply: reply::State::default(),
        turns: Arc::default(),
        activities: Arc::default(),
        filters: RefCell::default(),
        statuses: RefCell::default(),
        unread: RefCell::default(),
        quiet: Cell::default(),
        last_lines: RefCell::default(),
        theme: theme::Applied::default(),
        languages: highlight::Cache::default(),
        panel,
        _window_lock: window_lock,
        seen: Cell::default(),
        locale: locale::Applied::default(),
        web: web::State::default(),
        terminal: terminal::State::default(),
        restart: Cell::default(),
    }))
}

fn start(window: &AppWindow, gui: &Rc<Gui>, problem: Option<Problem>) {
    bind(window, gui);
    gui.seen.set(external::stamps(gui));
    gui.refresh();
    if let Some(problem) = problem {
        gui.warn(trf!("{problem}\nUsing the default settings for now.", problem));
    }
    match plugins::announce(&gui.context.borrow()) {
        Ok(Some(text)) => gui.tell(Tone::Note, &text),
        Ok(None) => {}
        Err(one) => gui.warn(one),
    }
    offer_bookmarks(window, gui);
    drop(thread::spawn(cache::tidy));
    gui.rescan();
}

/// 原本內建的書籤搬到市集了，更新後問一次
pub(super) fn offer_bookmarks(window: &AppWindow, gui: &Gui) {
    let offer = plugins::offer(&gui.context.borrow());
    match offer {
        Ok(Some(plugins::Offer::Install)) => settings::offer_bookmarks(gui, window),
        Ok(Some(plugins::Offer::AddMarketplace)) => gui.tell(Tone::Note, tr(
            "Bookmarks is now an extension, and your bookmarks are kept. Add the am-plugins marketplace in Settings → Core extensions, then install Bookmarks.",
        )),
        Ok(None) => {}
        Err(one) => gui.warn(one),
    }
}

/// 視窗關了：存設定頁打到一半的欄位；是按「重新啟動」關的就再開
fn finish(gui: &Gui, window: &AppWindow) -> Outcome {
    settings::flush(gui, window);
    if gui.restart.get() { restart::spawn() } else { Ok(()) }
}
