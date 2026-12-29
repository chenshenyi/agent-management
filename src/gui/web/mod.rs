//! 中間的網頁（`WKWebView`）。側欄選到網頁那一列時顯示，每隔一小段時間看一次：位置、要不要藏起來、標題與網址。
//! 每一頁有自己的網頁元件，選到才載入；選到別的只是藏起來，回來時還在原來的地方。網站資料由系統保管。

mod cookies;
pub mod place;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::{ComponentHandle as _, SharedString, Timer, TimerMode};

use super::main::events;
use super::ui::{AppWindow, DialogKind, Dialogs, Web as Page};
use super::{Gui, addons, dialogs, inspector};
use crate::actions::web::{self, PLUGIN, bookmarks, pages};
use crate::actions::{Context, inspect};
use crate::model::panel::Web;
use crate::model::workspace::tree::PAGE_PREFIX;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_webview::{Browser, State as Shown};

/// 選到網頁時多久看一次；打開選單時也靠它把網頁讓開
const WATCH: Duration = Duration::from_millis(50);
/// 標題或網址變了，隔多久才寫下來：有的網頁一直換標題
const SETTLED: Duration = Duration::from_secs(1);
/// 還在載入時等久一點，標題多半還沒有
const LOADING: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct State {
    browser: RefCell<Option<Browser>>,
    watch: Timer,
    /// 上次放上畫面的狀態
    shown: RefCell<Shown>,
    /// 正在看的那一頁寫下來的網址與標題
    written: RefCell<(String, String)>,
    /// 上次寫下來或換頁的時間
    since: Cell<Option<Instant>>,
    /// 最近看的那一頁
    last: RefCell<String>,
}

/// 網頁跳出訊息、等使用者回答時計時器與命令照跑，那時借不到就是 `None`
fn with_browser<T>(gui: &Gui, work: impl FnOnce(&mut Browser) -> T) -> Option<T> {
    let mut held = gui.web.browser.try_borrow_mut().ok()?;
    if held.is_none() {
        *held = Browser::new();
    }
    held.as_mut().map(work)
}

/// 正在看的網頁的網址；沒有是空的
fn current(gui: &Gui) -> String {
    let held = gui.web.browser.try_borrow().ok();
    held.and_then(|held| held.as_ref().map(|browser| browser.state().address)).unwrap_or_default()
}

/// 正在看哪一頁；不在主畫面（開著檔案、設定…）時沒有
fn visible(window: &AppWindow) -> bool {
    window.get_page() == 0 && !window.global::<Page<'_>>().get_current().is_empty()
}

fn note(gui: &Gui, text: &str) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Page<'_>>().set_note(text.into());
    }
}

/// 位置與顯示跟上畫面；沒開著網頁時什麼都不做
fn settle(gui: &Gui, window: &AppWindow) {
    if let Ok(held) = gui.web.browser.try_borrow()
        && let Some(browser) = held.as_ref()
    {
        browser.place(visible(window).then(|| place::frame(window)).flatten());
    }
}

fn watch(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    settle(gui, &window);
    let Ok(held) = gui.web.browser.try_borrow() else {
        return;
    };
    let (now, in_page) = held.as_ref().map_or_default(|browser| (browser.state(), browser.has_focus()));
    let page = window.global::<Page<'_>>();
    let wait = if now.loading { LOADING } else { SETTLED };
    if gui.web.since.get().is_none_or(|since| since.elapsed() >= wait) {
        record(gui, &page.get_current(), &now);
    }
    let before = gui.web.shown.replace(now.clone());
    // 打字中不換掉；游標已經到網頁裡就不算在打字
    let typing = page.get_typing() && !in_page;
    if !typing && page.get_address() != now.address.as_str() && !now.address.is_empty() {
        page.set_address(now.address.as_str().into());
    }
    if before == now {
        return;
    }
    if before.address != now.address {
        page.set_note(SharedString::new());
    }
    page.set_title(now.title.into());
    page.set_loading(now.loading);
    page.set_progress(format!("{:.3}", now.progress).parse().unwrap_or_default());
    page.set_back(now.back);
    page.set_forward(now.forward);
    page.set_problem(now.problem.into());
}

/// 網址或標題跟寫下來的不同就寫下來，側欄跟著換
fn record(gui: &Gui, id: &str, now: &Shown) {
    let wanted = (now.address.clone(), now.title.clone());
    if id.is_empty() || now.address.is_empty() || *gui.web.written.borrow() == wanted {
        return;
    }
    gui.web.since.set(Some(Instant::now()));
    gui.web.written.replace(wanted.clone());
    let id = id.to_owned();
    gui.background(
        move |context| pages::record(context, &id, &wanted.0, &wanted.1),
        |done, outcome| match outcome {
            Ok(()) => done.refresh(),
            Err(problem) => done.say(&problem.to_string()),
        },
    );
}

/// 正在看的那一頁換到完整的網址
fn navigate(gui: &Gui, window: &AppWindow, address: &str) {
    let page = window.global::<Page<'_>>();
    page.set_note(SharedString::new());
    let opened = with_browser(gui, |browser| browser.load(window.window(), address)).unwrap_or_default();
    if opened {
        page.set_opened(true);
        page.set_address(address.into());
        settle(gui, window);
    } else {
        page.set_note(trf!("Could not open {address}", address).into());
    }
}

/// 側欄選到 `key`：是網頁就換到那一頁，沒載入過才載入；不是就把網頁藏起來
pub fn follow(gui: &Gui, window: &AppWindow, key: &str) {
    let page = window.global::<Page<'_>>();
    let before = page.get_current();
    let wanted = key.strip_prefix(PAGE_PREFIX).filter(|_| gui.enabled(PLUGIN)).unwrap_or_default();
    if before == wanted {
        if !wanted.is_empty() && !page.get_opened() {
            focus_address(window);
        }
        return;
    }
    // 離開之前還沒寫下來的
    let left = gui.web.shown.take();
    if !left.loading {
        record(gui, &before, &left);
    }
    reset(&page);
    let found = if wanted.is_empty() { None } else { pages::get(&gui.context.borrow(), wanted).ok() };
    let id = found.as_ref().map(|one| one.id.as_str());
    page.set_current(id.unwrap_or_default().into());
    let loaded = if id.is_some() || gui.web.browser.try_borrow().is_ok_and(|held| held.is_some()) {
        with_browser(gui, |browser| {
            browser.select(id);
            browser.is_open()
        })
    } else {
        None
    };
    let Some(found) = found else {
        return gui.web.watch.stop();
    };
    gui.web.last.replace(found.id);
    gui.web.since.set(Some(Instant::now()));
    page.set_address(found.address.as_str().into());
    page.set_title(found.title.as_str().into());
    if loaded.unwrap_or_default() {
        page.set_opened(true);
        settle(gui, window);
    } else if found.address.is_empty() {
        focus_address(window);
    } else {
        navigate(gui, window, &found.address);
    }
    gui.web.written.replace((found.address, found.title));
    let me = Weak::clone(&gui.me);
    gui.web.watch.start(TimerMode::Repeated, WATCH, move || {
        if let Some(strong) = me.upgrade() {
            watch(&strong);
        }
    });
}

/// 工具列回到沒有網頁的樣子
fn reset(page: &Page<'_>) {
    page.set_opened(false);
    for clear in [Page::set_address, Page::set_title, Page::set_problem, Page::set_note] {
        clear(page, SharedString::new());
    }
    page.set_loading(false);
    page.set_back(false);
    page.set_forward(false);
}

/// 在側欄選到這一頁，收合中的上層也打開
fn reveal(gui: &Gui, id: &str) {
    events::show_main(gui);
    events::reveal(gui, &format!("{PAGE_PREFIX}{id}"));
}

/// 在 `directory` 開一頁並選到它；空的資料夾是選到的那一個，沒有選到就是家目錄
fn open(gui: &Gui, directory: PathBuf, address: &str) {
    let chosen = if directory.as_os_str().is_empty() { inspector::selected_directory(gui) } else { Some(directory) };
    let opened = {
        let context = gui.context.borrow();
        let place = chosen.unwrap_or_else(|| context.local.home.clone());
        pages::open(&context, &place, address)
    };
    match opened {
        Ok(page) => reveal(gui, &page.id),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

/// 關掉一頁，沒指定是正在看的；cookie 等網站資料留著。關掉選到的就改選它的資料夾
fn close(gui: &Gui, window: &AppWindow, id: Option<&str>) {
    let shown = window.global::<Page<'_>>().get_current();
    let id = id.unwrap_or(&shown);
    if id.is_empty() {
        return gui.say(&web::nothing_open().to_string());
    }
    let closed = {
        let context = gui.context.borrow();
        pages::get(&context, id).and_then(|page| pages::close(&context, &page.id).map(|()| page))
    };
    let page = match closed {
        Ok(page) => page,
        Err(problem) => return gui.say(&problem.to_string()),
    };
    with_browser(gui, |browser| browser.close(&page.id));
    if shown == page.id.as_str() {
        gui.select(&format!("{}{}", events::DIRECTORY_PREFIX, page.directory.display()));
    }
    gui.refresh();
}

/// 移除了「網頁」：畫面上的都收掉，開著哪些留在檔案裡
pub fn leave(gui: &Gui, window: &AppWindow) {
    if let Ok(mut held) = gui.web.browser.try_borrow_mut()
        && let Some(browser) = held.as_mut()
    {
        browser.close_all();
    }
    if !window.global::<Page<'_>>().get_current().is_empty() {
        gui.select("");
    }
}

/// 側欄網頁那一列的右鍵選單；不必先選到它
pub fn row_action(gui: &Gui, id: &str, name: &str) {
    if name == "close" {
        return act(gui, Web::Close { id: Some(id.to_owned()) });
    }
    let outcome = pages::get(&gui.context.borrow(), id).and_then(|page| match name {
        _ if page.address.is_empty() => Err(web::nothing_open()),
        "browser" => web::address(&page.address).and_then(|address| inspect::open_url(&address)),
        _ => {
            inspector::copy_text(gui, &page.address);
            Ok(())
        }
    });
    if let Err(problem) = outcome {
        gui.say(&problem.to_string());
    }
}

fn focus_address(window: &AppWindow) {
    let page = window.global::<Page<'_>>();
    page.set_focus_address(page.get_focus_address().wrapping_add(1));
}

/// 視窗按鈕與命令列都走這裡
pub fn act(gui: &Gui, action: Web) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    if !gui.enabled(PLUGIN) {
        return gui.say(tr("The web page extension was removed"));
    }
    let on_page = |work: fn(&Browser)| {
        let done = with_browser(gui, |browser| browser.is_open().then(|| work(browser)));
        if done.flatten().is_none() {
            gui.say(&web::nothing_open().to_string());
        }
    };
    match action {
        Web::Show { id } => show(gui, id),
        Web::Open { address, directory } => match web::address(&address) {
            Ok(address) => open(gui, directory, &address),
            Err(problem) => gui.say(&problem.to_string()),
        },
        Web::New { directory } => open(gui, directory, ""),
        Web::Back => on_page(Browser::back),
        Web::Forward => on_page(Browser::forward),
        // 第一次就沒打開的（伺服器還沒起來）沒有東西可以重新載入，再開一次
        Web::Reload => match window.global::<Page<'_>>().get_address() {
            address if current(gui).is_empty() && window.global::<Page<'_>>().get_opened() => {
                navigate(gui, &window, &address);
            }
            _ => on_page(Browser::reload),
        },
        Web::Browser => {
            let opened = match current(gui) {
                address if address.is_empty() => Err(web::nothing_open()),
                address => web::address(&address).and_then(|address| inspect::open_url(&address)),
            };
            if let Err(problem) = opened {
                gui.say(&problem.to_string());
            }
        }
        Web::Close { id } => close(gui, &window, id.as_deref()),
        Web::Clear => ask_clear(gui, &window),
        Web::Import { sites } => cookies::ask(gui, &window, &sites),
    }
}

/// 沒指定就是最近看的，還沒看過是第一個
fn show(gui: &Gui, id: Option<String>) {
    let open = pages::list(&gui.context.borrow()).unwrap_or_default();
    let last = id.unwrap_or_else(|| gui.web.last.borrow().clone());
    match open.iter().find(|one| one.id == last).or_else(|| open.first()) {
        Some(page) => reveal(gui, &page.id),
        None => gui.say(&web::nothing_open().to_string()),
    }
}

fn ask_clear(gui: &Gui, window: &AppWindow) {
    if window.global::<Dialogs<'_>>().get_kind() != DialogKind::None {
        return;
    }
    let texts = [
        tr("Clear website data"),
        tr("Cookies, caches and everything else websites stored in this app will be deleted. Safari is not affected."),
        tr("You will be signed out of every site here."),
        tr("Clear"),
    ];
    dialogs::ask_confirm(gui, window, texts, dialogs::Confirm::ClearWebsites);
}

/// 使用者確認之後
pub fn clear(gui: &Gui) {
    let me = Weak::clone(&gui.me);
    with_browser(gui, |browser| {
        browser.clear(move || {
            if let Some(strong) = me.upgrade() {
                note(&strong, tr("Website data was cleared"));
                reload(&strong);
            }
        });
    });
}

/// 載入過的網頁都重新載入；從系統的回呼裡叫，所以借不到就算了
fn reload(gui: &Gui) {
    if let Ok(held) = gui.web.browser.try_borrow()
        && let Some(browser) = held.as_ref()
    {
        browser.reload_all();
    }
}

/// 把目前這一頁存到它所在的資料夾
fn bookmark(gui: &Gui) {
    let Some(directory) = inspector::selected_directory(gui) else {
        return gui.say(&web::nothing_open().to_string());
    };
    let Shown { address, title, .. } = gui.web.shown.borrow().clone();
    let work = move |context: &Context| -> Outcome<String> {
        let made = bookmarks::add(context, &directory, &title, &address)?;
        let folder = made.directory.file_name().unwrap_or_default().to_string_lossy();
        Ok(trf!("Bookmarked in {folder}", folder))
    };
    gui.spawn(tr("Saving…"), work, |done, outcome| {
        note(done, &outcome.unwrap_or_else(|problem| problem.to_string()));
        addons::tab::refresh(done, None, None);
    });
}

/// 看著網頁時按的快捷鍵；處理了就回傳真
pub fn handle(gui: &Weak<Gui>, event: &WindowEvent) -> bool {
    let WindowEvent::KeyboardInput { event, .. } = event else {
        return false;
    };
    let Some(gui) = gui.upgrade().filter(|_| event.state == ElementState::Pressed && !event.repeat) else {
        return false;
    };
    let Some(window) = gui
        .window
        .upgrade()
        .filter(|window| visible(window) && window.global::<Dialogs<'_>>().get_kind() == DialogKind::None)
    else {
        return false;
    };
    match dialogs::jump::command_key(&event.logical_key, event.physical_key) {
        Some(('l', false)) => focus_address(&window),
        Some(('r', false)) => act(&gui, Web::Reload),
        Some(('[', false)) => act(&gui, Web::Back),
        Some((']', false)) => act(&gui, Web::Forward),
        _ => return false,
    }
    true
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Page<'_>>();
    let moving = Rc::clone(gui);
    page.on_moved(move || {
        if let Some(shown) = moving.window.upgrade() {
            settle(&moving, &shown);
        }
    });
    let going = Rc::clone(gui);
    page.on_go(move |text| match web::address(&text) {
        Ok(address) => {
            if let Some(shown) = going.window.upgrade() {
                navigate(&going, &shown, &address);
                // 打不開也記著：伺服器起來之後回到這一列還能重新載入
                let wanted = Shown { address, ..Shown::default() };
                record(&going, &shown.global::<Page<'_>>().get_current(), &wanted);
            }
        }
        Err(problem) => note(&going, &problem.to_string()),
    });
    let acting = Rc::clone(gui);
    page.on_act(move |name| match name.as_str() {
        "new" => act(&acting, Web::New { directory: PathBuf::new() }),
        "back" => act(&acting, Web::Back),
        "forward" => act(&acting, Web::Forward),
        "reload" => act(&acting, Web::Reload),
        "browser" => act(&acting, Web::Browser),
        "clear" => act(&acting, Web::Clear),
        "import" => act(&acting, Web::Import { sites: web::host(&current(&acting)).to_owned() }),
        "bookmark" => bookmark(&acting),
        "close" => act(&acting, Web::Close { id: None }),
        "stop" => {
            if let Some(browser) = acting.web.browser.borrow().as_ref() {
                browser.stop();
            }
        }
        _ => {}
    });
    cookies::bind(window, gui);
}
