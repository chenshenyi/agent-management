//! 待處理總覽：把等著使用者的事放上側欄的數字與那一頁，點了跳過去。

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use std::thread;

use jiff::Timestamp;
use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::window::Window;
use slint::{ComponentHandle as _, Model as _};

use super::super::super::Gui;
use super::super::super::addons::tab;
use super::super::super::addons::tabs::changes::OPEN;
use super::super::super::inspector;
use super::super::super::settings;
use super::super::super::ui::{AppWindow, TagLine, Waiting};
use super::super::events::{self, DIRECTORY_PREFIX};
use super::super::pages::{self, waiting as page};
use super::super::view::{list, short, sync};
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remote::{requested, review as reviews, watch};
use crate::actions::session::attention::{self, Entry, Open, Watch};
use crate::model::panel::Tab;
use crate::model::session::marks;
use am_core::locale::tr;
use am_core::trf;
use am_notify::Notifier;

/// 總覽是第幾個畫面（`ui/app.slint` 的 `page`）
pub const PAGE: i32 = 4;

/// 合成一則的通知的代號
const SEVERAL: &str = "several";
/// 一次超過幾件就合成一則通知
const SEPARATE: usize = 3;
/// 至少隔多久才再看 session 盯著的 MR（秒）；讀檔案判斷該不該看也不必更勤
const FOLLOW: i64 = 30;

#[derive(Debug, Default)]
pub struct State {
    entries: RefCell<Vec<Entry>>,
    /// 收合著的組與只看的那一種；留到關掉視窗
    folded: RefCell<BTreeSet<String>>,
    filter: RefCell<String>,
    watch: RefCell<Watch>,
    notifier: RefCell<Notifier>,
    /// Dock 圖示上現在的數字
    badge: Cell<usize>,
    /// 上次去問網站有沒有人請你 review 的時間（Unix 秒）；問不到的也算，才不會一直重試
    asked: Cell<i64>,
    /// 上次看 session 盯著的 MR 的時間（Unix 秒）
    followed: Cell<i64>,
}

fn has_focus(window: &AppWindow) -> bool {
    window.window().with_winit_window(Window::has_focus).unwrap_or(false)
}

/// 使用者正看著選到的 session：視窗在最前面、停在主畫面
pub fn watching(window: &AppWindow) -> bool {
    window.get_page() == 0 && has_focus(window)
}

/// 換成背景收集好的新清單
pub fn update(gui: &Gui, window: &AppWindow, mut entries: Vec<Entry>) {
    attention::sort(&mut entries);
    show(gui, window, &entries);
    notify(gui, &entries, has_focus(window));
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
        let place = one.place().and_then(Path::file_name);
        let detail = match place {
            Some(name) => format!("{} · {}", one.kind.label(), name.to_string_lossy()),
            None => one.kind.label().to_owned(),
        };
        notifier.send(&one.event, &one.title, &detail);
    }
}

/// 定時在背景問網站有沒有人請你 review；總覽開著時問得勤一點。問不到就照舊，GitHub 分頁會說原因
pub fn ask(gui: &Gui) {
    let watching = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE);
    let every = if watching { requested::EVERY_WHILE_WATCHING } else { requested::EVERY };
    let now = Timestamp::now().as_second();
    let asked = &gui.attention.asked;
    if now.saturating_sub(asked.get()) < every || !requested::due(&gui.context.borrow(), now, every) {
        return;
    }
    asked.set(now);
    let context = gui.context.borrow().clone();
    // 查到的記在檔案裡，視窗下次重讀就有；不走 `jobs`，那會清掉使用者正在做的那件事的忙碌狀態
    drop(thread::spawn(move || drop(requested::check(&context))));
}

/// 定時在背景看 session 盯著的 MR 有沒有新消息，有就送給它
pub fn follow(gui: &Gui) {
    let now = Timestamp::now().as_second();
    let followed = &gui.attention.followed;
    if now.saturating_sub(followed.get()) < FOLLOW || !watch::due(&gui.context.borrow(), now) {
        return;
    }
    followed.set(now);
    let context = gui.context.borrow().clone();
    // 問不到的下次再問；GitHub、GitLab 分頁會說原因
    drop(thread::spawn(move || drop(watch::check(&context))));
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
    let snapshot = gui.snapshot.borrow();
    let state = &gui.attention;
    let filter = page::still_there(entries, &state.filter.borrow()).to_owned();
    let rows = page::rows(entries, &state.folded.borrow(), &filter, |place| {
        (pages::label(&snapshot, place), short(&context, place).into())
    });
    state.filter.replace(filter.clone());
    sync(&shown.get_rows(), rows, PartialEq::eq, |new| shown.set_rows(new));
    let tags = page::tags(entries, &filter);
    let lines = |limit| page::lines(tags.clone(), limit).into_iter().map(|one| TagLine { options: list(one) });
    // `TagLine` 裡的清單每次都是新的，內容沒變就不換，標籤才不會一直重畫
    let narrow: Vec<TagLine> = lines(page::NARROW).collect();
    let wide: Vec<TagLine> = lines(page::WIDE).collect();
    let same = |one: &TagLine, other: &TagLine| one.options.iter().eq(other.options.iter());
    sync(&shown.get_narrow_tags(), narrow, same, |new| shown.set_narrow_tags(new));
    sync(&shown.get_wide_tags(), wide, same, |new| shown.set_wide_tags(new));
    shown.set_count(i32::try_from(attention::count(entries)).unwrap_or(i32::MAX));
}

/// 收合或篩選變了：用手上的清單重畫
fn redraw(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        show(gui, &window, &gui.attention.entries.borrow());
    }
}

fn find(gui: &Gui, event: &str) -> Option<Entry> {
    gui.attention.entries.borrow().iter().find(|one| one.event == event).cloned()
}

/// 跳到那件事
pub fn open(gui: &Gui, entry: &Entry) {
    if let Some(window) = gui.window.upgrade() {
        window.set_page(0);
    }
    let folder = || events::reveal(gui, &format!("{DIRECTORY_PREFIX}{}", entry.directory.display()));
    match &entry.open {
        Open::Session => show_session(gui, &entry.id),
        Open::Approval => {
            folder();
            inspector::set_tab(gui, Tab::Approval);
        }
        Open::Todo => {
            folder();
            inspector::set_tab(gui, Tab::Todo);
        }
        Open::Comment => {
            folder();
            inspector::show_comment(gui, &entry.directory, &entry.id);
        }
        Open::Opened(key) => {
            folder();
            tab::jump(gui, "snapshots", format!("{OPEN}{key}"));
        }
        Open::Review(url) => {
            folder();
            review(gui, &entry.directory, url);
        }
        Open::Settings(name) => settings::show(gui, None, Some(*name), None, None),
    }
}

/// 在背景抓下那個 MR，抓好就打開「改動」分頁；等的時候選到別的地方就不換過去
fn review(gui: &Gui, directory: &Path, url: &str) {
    let selected = gui.selected.borrow().clone();
    let (place, url) = (directory.to_path_buf(), url.to_owned());
    let work = move |context: &Context| reviews::open(context, &Target::open(&place)?, &url);
    gui.spawn(tr("Fetching the MR…"), work, move |done, outcome| {
        let key = events::report(done, outcome).filter(|_| *done.selected.borrow() == selected);
        if let Some(key) = key {
            tab::jump(done, "snapshots", format!("{OPEN}{key}"));
        }
    });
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
    let folding = Rc::clone(gui);
    shown.on_fold(move |kind| {
        {
            let mut folded = folding.attention.folded.borrow_mut();
            if !folded.remove(kind.as_str()) {
                folded.insert(kind.to_string());
            }
        }
        redraw(&folding);
    });
    let filtering = Rc::clone(gui);
    shown.on_filter(move |kind| {
        // 再按一次回到全部
        let next = if *filtering.attention.filter.borrow() == kind.as_str() { String::new() } else { kind.into() };
        filtering.attention.filter.replace(next);
        redraw(&filtering);
    });
    let clearing = Rc::clone(gui);
    shown.on_dismiss_all(move || {
        let outcome = attention::mark_all_seen(&clearing.context.borrow());
        events::report(&clearing, outcome);
    });
}
