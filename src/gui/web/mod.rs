//! 中間的網頁（`WKWebView`）。頁面開著時每隔一小段時間看一次：位置、要不要藏起來、標題與網址。
//! 離開這一頁只是藏起來，回來時還在原來的地方；網站資料由系統保管。

mod cookies;
mod place;

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::{ComponentHandle as _, SharedString, Timer, TimerMode};

use super::main::events::selected_directory;
use super::ui::{AppWindow, DialogKind, Dialogs, Web as Page};
use super::{Gui, addons, dialogs};
use crate::actions::web::{self, PLUGIN, bookmarks};
use crate::actions::{Context, inspect};
use crate::model::panel::Web;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_webview::{Browser, State as Shown};

/// 網頁是第幾個畫面（`ui/app.slint` 的 `page`）
const PAGE: i32 = 5;
/// 頁面開著時多久看一次；打開選單時也靠它把網頁讓開
const WATCH: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct State {
    browser: RefCell<Option<Browser>>,
    watch: Timer,
    /// 上次放上畫面的狀態
    shown: RefCell<Shown>,
}

fn with_browser<T>(gui: &Gui, work: impl FnOnce(&mut Browser) -> T) -> Option<T> {
    let mut held = gui.web.browser.borrow_mut();
    if held.is_none() {
        *held = Browser::new();
    }
    held.as_mut().map(work)
}

/// 目前網頁的網址；沒開是空的
fn current(gui: &Gui) -> String {
    gui.web.browser.borrow().as_ref().map_or_default(|browser| browser.state().address)
}

fn note(gui: &Gui, text: &str) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Page<'_>>().set_note(text.into());
    }
}

fn show(gui: &Gui, window: &AppWindow) {
    window.set_page(PAGE);
    let me = Weak::clone(&gui.me);
    gui.web.watch.start(TimerMode::Repeated, WATCH, move || {
        if let Some(strong) = me.upgrade() {
            watch(&strong);
        }
    });
    if !window.global::<Page<'_>>().get_opened() {
        focus_address(window);
    }
}

/// 位置與顯示跟上畫面；沒開著網頁時什麼都不做
fn settle(gui: &Gui, window: &AppWindow) {
    // 網頁跳出訊息、等使用者回答時計時器照跑，那時不能再借一次
    if let Ok(held) = gui.web.browser.try_borrow()
        && let Some(browser) = held.as_ref()
    {
        browser.place((window.get_page() == PAGE).then(|| place::frame(window)).flatten());
    }
}

fn watch(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    settle(gui, &window);
    if window.get_page() != PAGE {
        return gui.web.watch.stop();
    }
    let Ok(held) = gui.web.browser.try_borrow() else {
        return;
    };
    let (now, in_page) = held.as_ref().map_or_default(|browser| (browser.state(), browser.has_focus()));
    let page = window.global::<Page<'_>>();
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

/// 打開完整的網址，換到網頁那一頁
fn open(gui: &Gui, window: &AppWindow, address: &str) {
    show(gui, window);
    let page = window.global::<Page<'_>>();
    page.set_note(SharedString::new());
    let opened = with_browser(gui, |browser| browser.load(window.window(), address)).unwrap_or_default();
    if opened {
        page.set_opened(true);
        page.set_address(address.into());
    } else {
        page.set_note(trf!("Could not open {address}", address).into());
    }
}

/// 關掉網頁；cookie 等網站資料留著
pub fn close(gui: &Gui, window: &AppWindow) {
    if let Some(browser) = gui.web.browser.borrow_mut().as_mut() {
        browser.close();
    }
    gui.web.shown.take();
    let page = window.global::<Page<'_>>();
    page.set_opened(false);
    for clear in [Page::set_address, Page::set_title, Page::set_problem, Page::set_note] {
        clear(&page, SharedString::new());
    }
    page.set_loading(false);
    page.set_back(false);
    page.set_forward(false);
    if window.get_page() == PAGE {
        window.set_page(0);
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
    let on_page = |work: fn(&Browser)| match gui.web.browser.borrow().as_ref().filter(|one| one.is_open()) {
        Some(browser) => work(browser),
        None => gui.say(&web::nothing_open().to_string()),
    };
    match action {
        Web::Show => show(gui, &window),
        Web::Open { address } => match web::address(&address) {
            Ok(address) => open(gui, &window, &address),
            Err(problem) => gui.say(&problem.to_string()),
        },
        Web::Back => on_page(Browser::back),
        Web::Forward => on_page(Browser::forward),
        Web::Reload => on_page(Browser::reload),
        Web::Browser => {
            let opened = match current(gui) {
                address if address.is_empty() => Err(web::nothing_open()),
                address => web::address(&address).and_then(|address| inspect::open_url(&address)),
            };
            if let Err(problem) = opened {
                gui.say(&problem.to_string());
            }
        }
        Web::Close => close(gui, &window),
        Web::Clear => ask_clear(gui, &window),
        Web::Import { sites } => cookies::ask(gui, &window, &sites),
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

/// 開著網頁就重新載入；從系統的回呼裡叫，所以借不到就算了
fn reload(gui: &Gui) {
    if let Ok(held) = gui.web.browser.try_borrow()
        && let Some(browser) = held.as_ref()
    {
        browser.reload();
    }
}

/// 把目前這一頁存到選到的資料夾
fn bookmark(gui: &Gui) {
    let directory = match selected_directory(gui) {
        Ok(directory) => directory,
        Err(problem) => return gui.say(&problem.to_string()),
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

/// 在網頁那一頁按的快捷鍵；處理了就回傳真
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
        .filter(|window| window.get_page() == PAGE && window.global::<Dialogs<'_>>().get_kind() == DialogKind::None)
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
        Ok(address) => act(&going, Web::Open { address }),
        Err(problem) => note(&going, &problem.to_string()),
    });
    let acting = Rc::clone(gui);
    page.on_act(move |name| match name.as_str() {
        "show" => act(&acting, Web::Show),
        "back" => act(&acting, Web::Back),
        "forward" => act(&acting, Web::Forward),
        "reload" => act(&acting, Web::Reload),
        "browser" => act(&acting, Web::Browser),
        "clear" => act(&acting, Web::Clear),
        "import" => act(&acting, Web::Import { sites: web::host(&current(&acting)).to_owned() }),
        "bookmark" => bookmark(&acting),
        "close" => act(&acting, Web::Close),
        "stop" => {
            if let Some(browser) = acting.web.browser.borrow().as_ref() {
                browser.stop();
            }
        }
        _ => {}
    });
    cookies::bind(window, gui);
}
