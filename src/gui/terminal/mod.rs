//! 中間的終端機。側欄選到終端機那一列時顯示；選到別的只是藏起來，裡面的程式照跑。
//! 畫面是 xterm.js（`am-webview` 的 `Console`），shell 在 `am-terminal`，一個終端機一組，見 `live.rs`。

mod live;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use slint::{Color, ComponentHandle as _, SharedString, Timer, TimerMode};

use super::main::events;
use super::ui::{AppWindow, DialogKind, Dialogs, Terminal as Page, Theme};
use super::web::place;
use super::{Gui, dialogs, inspector};
use crate::actions::inspect;
use crate::actions::session::open;
use crate::actions::web;
use crate::actions::web::terminals::{self, PLUGIN};
use crate::model::panel::Terminal as Request;
use crate::model::workspace::tree::TERMINAL_PREFIX;
use am_core::locale::tr;
use am_core::{trf, trn};
use am_terminal::Size;
use am_webview::{Console, Frame, Message, Style};
use live::{Ended, Live};

/// 選到終端機時多久看一次：打開選單時靠它把畫面讓開，換主題時換顏色
const WATCH: Duration = Duration::from_millis(50);
/// 標題多久寫一次：有的程式一直換
const TITLES: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct State {
    /// 這次開過的；沒開過的只在 `terminals.json`
    live: RefCell<BTreeMap<String, Rc<Live>>>,
    watch: Timer,
    titles: Timer,
    style: RefCell<Style>,
    /// 出現之後把鍵盤焦點放進去
    wants_focus: Cell<bool>,
    /// 最近看的那一個
    last: RefCell<String>,
    /// 已經請主執行緒來拿輸出，還沒來
    waking: Arc<AtomicBool>,
}

fn find(gui: &Gui, id: &str) -> Option<Rc<Live>> {
    gui.terminal.live.borrow().get(id).cloned()
}

fn all(gui: &Gui) -> Vec<(String, Rc<Live>)> {
    gui.terminal.live.borrow().iter().map(|(id, live)| (id.clone(), Rc::clone(live))).collect()
}

/// 正在跑程式的有幾個
pub fn busy(gui: &Gui) -> usize {
    all(gui).iter().filter(|(_, live)| live.busy()).count()
}

/// 關掉視窗會停掉什麼；沒有是空的
pub fn warning(gui: &Gui) -> String {
    match busy(gui) {
        0 => String::new(),
        count => trn!(
            count,
            "A program is still running in {count} terminal; it will be stopped."
                | "Programs are still running in {count} terminals; they will be stopped."
        ),
    }
}

fn hex(color: Color) -> String {
    let [red, green, blue, alpha] = [color.red(), color.green(), color.blue(), color.alpha()];
    format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
}

fn style(window: &AppWindow) -> Style {
    let theme = window.global::<Theme<'_>>();
    Style { background: hex(theme.get_card()), text: hex(theme.get_text()), selection: hex(theme.get_text_selection()) }
}

/// 換主題或深淺色後，開著的都換顏色
fn restyle(gui: &Gui, window: &AppWindow) {
    let now = style(window);
    if gui.terminal.style.replace(now.clone()) != now {
        for console in all(gui).iter().filter_map(|(_, live)| live.console.as_ref()) {
            console.restyle(&now);
        }
    }
}

/// 鍵盤焦點在終端機裡就拿回視窗；回傳有沒有拿
pub fn release_focus(gui: &Gui) -> bool {
    let current = gui.window.upgrade().map(|window| window.global::<Page<'_>>().get_current());
    let live = current.and_then(|current| find(gui, &current));
    let console = live.as_ref().and_then(|live| live.console.as_ref()).filter(|console| console.has_focus());
    console.inspect(|console| console.release_focus()).is_some()
}

/// 下一次放上畫面時把焦點還給終端機
pub fn restore_focus(gui: &Gui) {
    gui.terminal.wants_focus.set(true);
}

/// 位置、顯示與焦點跟上畫面
fn settle(gui: &Gui, window: &AppWindow) {
    let page = window.global::<Page<'_>>();
    let Some(live) = find(gui, &page.get_current()) else {
        return;
    };
    let Some(console) = &live.console else {
        return;
    };
    let frame = Frame { x: page.get_left(), y: page.get_top(), width: page.get_width(), height: page.get_height() };
    let shown = (window.get_page() == 0 && place::free(window, frame)).then_some(frame);
    if shown.is_none() && console.has_focus() {
        // 讓開之後再回來，接著打字
        gui.terminal.wants_focus.set(true);
    }
    console.place(shown);
    if shown.is_some() && gui.terminal.wants_focus.replace(false) {
        console.focus();
    }
}

/// 請主執行緒來拿輸出；已經請過就不再請
fn waker(gui: &Gui) -> impl Fn() + Send + Clone + 'static {
    let waking = Arc::clone(&gui.terminal.waking);
    let window = gui.window.clone();
    move || {
        if !waking.swap(true, Ordering::AcqRel) {
            // 失敗是視窗已經關了
            drop(window.upgrade_in_event_loop(|shown| shown.global::<Page<'_>>().invoke_output()));
        }
    }
}

fn pump(gui: &Gui) {
    gui.terminal.waking.store(false, Ordering::Release);
    for (id, live) in all(gui) {
        if let Some(ended) = live.pump() {
            finish(gui, &id, &live, ended);
        }
    }
}

/// shell 結束：關掉那一列；一開就失敗的留著，說明原因
fn finish(gui: &Gui, id: &str, live: &Live, ended: Ended) {
    if ended.at_once {
        tell(gui, id, live, trf!("The shell ended with code {code}", code = ended.code));
    } else {
        remove(gui, id);
    }
}

fn tell(gui: &Gui, id: &str, live: &Live, text: String) {
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Page<'_>>();
        if page.get_current() == id {
            page.set_note(text.as_str().into());
        }
    }
    live.note.replace(text);
}

/// 終端機的畫面說了一句話
fn heard(gui: &Gui, id: &str, message: Message) {
    let Some(live) = find(gui, id) else {
        return;
    };
    match message {
        Message::Size { columns, rows } => {
            // 焦點可能在網頁載入好之前就給了它，那一次不算
            if let Some(console) = live.console.as_ref().filter(|one| one.has_focus()) {
                console.focus();
            }
            if let Err(problem) = live.resize(Size { columns, rows }, waker(gui)) {
                tell(gui, id, &live, problem.to_string());
            }
            // 重新載入期間積著的
            waker(gui)();
        }
        Message::Input(bytes) => live.write(bytes),
        Message::Drawn(count) => {
            live.drawn(count);
            // 不在這裡接著送：shell 結束時會丟掉正在說話的畫面
            waker(gui)();
        }
        Message::Lost => live.lost(),
        Message::Title(text) => {
            live.title.replace(Some(text));
            name_later(gui);
        }
        Message::Link(address) => {
            if let Err(problem) = web::address(&address).and_then(|one| inspect::open_url(&one)) {
                gui.say(&problem.to_string());
            }
        }
        Message::Copy(text) => inspector::copy_text(gui, &text),
    }
}

/// 過一下再把換過的標題一起寫下來，側欄跟著換
fn name_later(gui: &Gui) {
    if gui.terminal.titles.running() {
        return;
    }
    let me = Weak::clone(&gui.me);
    gui.terminal.titles.start(TimerMode::SingleShot, TITLES, move || {
        if let Some(strong) = me.upgrade() {
            write_titles(&strong);
        }
    });
}

fn write_titles(gui: &Gui) {
    let changed: Vec<(String, String)> =
        all(gui).into_iter().filter_map(|(id, live)| live.title.take().map(|text| (id, text))).collect();
    gui.background(
        move |context| changed.iter().try_for_each(|(id, text)| terminals::rename(context, id, text)),
        |done, outcome| match outcome {
            Ok(()) => {
                show_title(done);
                done.refresh();
            }
            Err(problem) => done.say(&problem.to_string()),
        },
    );
}

fn show_title(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Page<'_>>();
        if let Ok(found) = terminals::get(&gui.context.borrow(), &page.get_current()) {
            page.set_title(found.label().into());
        }
    }
}

/// 這一個的畫面；沒開過、或 shell 已經結束就重新做。畫面說了大小才開 shell
fn revive(gui: &Gui, window: &AppWindow, id: &str, directory: &Path) -> Rc<Live> {
    if let Some(live) = find(gui, id).filter(|live| !live.over()) {
        return live;
    }
    // 新的 shell 沒有在跑之前的程式，名稱從頭來
    if let Err(problem) = terminals::rename(&gui.context.borrow(), id, "") {
        gui.say(&problem.to_string());
    }
    keep(gui, id, Live::new(directory.to_path_buf(), console(gui, window, id)))
}

fn keep(gui: &Gui, id: &str, live: Live) -> Rc<Live> {
    let live = Rc::new(live);
    let before = gui.terminal.live.borrow_mut().insert(id.to_owned(), Rc::clone(&live));
    drop(before);
    live
}

fn console(gui: &Gui, window: &AppWindow, id: &str) -> Option<Console> {
    let (me, own) = (Weak::clone(&gui.me), id.to_owned());
    let told = move |message| {
        if let Some(strong) = me.upgrade() {
            heard(&strong, &own, message);
        }
    };
    Console::new(window.window(), &style(window), told)
}

/// 側欄選到 `key`：是終端機就換到那一個；不是就把終端機藏起來
pub fn follow(gui: &Gui, window: &AppWindow, key: &str) {
    let page = window.global::<Page<'_>>();
    let before = page.get_current();
    let wanted = key.strip_prefix(TERMINAL_PREFIX).filter(|_| gui.enabled(PLUGIN)).unwrap_or_default();
    if before != wanted
        && let Some(live) = find(gui, &before)
        && let Some(console) = &live.console
    {
        console.place(None);
    }
    let found = if wanted.is_empty() { None } else { terminals::get(&gui.context.borrow(), wanted).ok() };
    let Some(found) = found else {
        page.set_current(SharedString::new());
        return gui.terminal.watch.stop();
    };
    restyle(gui, window);
    let live = revive(gui, window, &found.id, &found.directory);
    page.set_current(found.id.as_str().into());
    show_title(gui);
    page.set_note(live.note.borrow().as_str().into());
    gui.terminal.last.replace(found.id);
    gui.terminal.wants_focus.set(true);
    settle(gui, window);
    let me = Weak::clone(&gui.me);
    gui.terminal.watch.start(TimerMode::Repeated, WATCH, move || {
        if let Some(strong) = me.upgrade()
            && let Some(shown) = strong.window.upgrade()
        {
            restyle(&strong, &shown);
            settle(&strong, &shown);
        }
    });
}

/// 在側欄選到這一個，收合中的上層也打開
fn reveal(gui: &Gui, id: &str) {
    events::show_main(gui);
    events::reveal(gui, &format!("{TERMINAL_PREFIX}{id}"));
}

/// 在 `directory` 開一個並選到它；空的資料夾是選到的那一個，沒有選到就是家目錄
fn create(gui: &Gui, directory: PathBuf) {
    let chosen = if directory.as_os_str().is_empty() { inspector::selected_directory(gui) } else { Some(directory) };
    let made = {
        let context = gui.context.borrow();
        let place = chosen.unwrap_or_else(|| context.local.home.clone());
        terminals::open(&context, &place, None)
    };
    match made {
        Ok(one) => reveal(gui, &one.id),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

/// 跑一支本程式寫好的腳本並選到它；別處的檔案不跑
fn run(gui: &Gui, window: &AppWindow, directory: &Path, script: PathBuf, session: Option<String>) {
    let made = {
        let context = gui.context.borrow();
        if !script.starts_with(context.local.cache()) {
            return;
        }
        terminals::open(&context, directory, session)
    };
    match made {
        Ok(one) => {
            let live = Live::new(directory.to_path_buf(), console(gui, window, &one.id)).scripted(script);
            keep(gui, &one.id, live);
            reveal(gui, &one.id);
        }
        Err(problem) => gui.say(&problem.to_string()),
    }
}

/// 沒指定就是最近看的，還沒看過是第一個
fn show(gui: &Gui, id: Option<String>) {
    let open = terminals::list(&gui.context.borrow()).unwrap_or_default();
    let last = id.unwrap_or_else(|| gui.terminal.last.borrow().clone());
    match open.iter().find(|one| one.id == last).or_else(|| open.first()) {
        Some(one) => reveal(gui, &one.id),
        None => gui.say(tr("No terminal is open")),
    }
}

/// 關掉一個，沒指定是正在看的；還有程式在跑就先問
fn close(gui: &Gui, window: &AppWindow, id: Option<String>) {
    let id = id.unwrap_or_else(|| window.global::<Page<'_>>().get_current().into());
    if id.is_empty() {
        return gui.say(tr("No terminal is open"));
    }
    if !find(gui, &id).is_some_and(|live| live.busy()) {
        return remove(gui, &id);
    }
    if window.global::<Dialogs<'_>>().get_kind() != DialogKind::None {
        return gui.say(tr("Close the open dialog first"));
    }
    let name = terminals::get(&gui.context.borrow(), &id).map_or_default(|one| one.label());
    let body = trf!("A program is still running in “{name}”. Closing the terminal stops it.", name);
    let texts = [tr("Close terminal"), body.as_str(), "", tr("Close")];
    dialogs::ask_confirm(gui, window, texts, dialogs::Confirm::CloseTerminal(id));
}

/// 關掉並結束裡面的 shell；關掉選到的就改選它的資料夾
pub fn remove(gui: &Gui, id: &str) {
    let closed = {
        let context = gui.context.borrow();
        terminals::get(&context, id).and_then(|one| terminals::close(&context, &one.id).map(|()| one))
    };
    let taken = gui.terminal.live.borrow_mut().remove(id);
    drop(taken);
    let one = match closed {
        Ok(one) => one,
        Err(problem) => return gui.say(&problem.to_string()),
    };
    let shown = gui.window.upgrade().is_some_and(|window| window.global::<Page<'_>>().get_current() == one.id.as_str());
    if shown {
        // 在裡面接手的 session 結束了：回到它的對話
        let session = one.session.filter(|held| matches!(gui.context.borrow().store.get(held), Ok(Some(_))));
        let folder = || format!("{}{}", events::DIRECTORY_PREFIX, one.directory.display());
        gui.select(&session.map_or_else(folder, |held| events::session_key(&held)));
    }
    gui.refresh();
}

/// 移除了「終端機」：收掉畫面上的；有程式在跑的留著，加回來還在
pub fn leave(gui: &Gui, window: &AppWindow) {
    if !window.global::<Page<'_>>().get_current().is_empty() {
        gui.select("");
    }
    let idle: Vec<Rc<Live>> =
        gui.terminal.live.borrow_mut().extract_if(.., |_, live| !live.busy()).map(|(_, live)| live).collect();
    drop(idle);
}

/// 在設定的終端機 App 打開同一個資料夾
fn external(gui: &Gui, id: &str) {
    let context = gui.context.borrow().clone();
    let opened = terminals::get(&context, id).and_then(|one| open::shell(&context, &one.directory));
    if let Err(problem) = opened {
        gui.say(&problem.to_string());
    }
}

/// 側欄終端機那一列的右鍵選單；不必先選到它
pub fn row_action(gui: &Gui, id: &str, name: &str) {
    match name {
        "external" => external(gui, id),
        "close" => act(gui, Request::Close { id: Some(id.to_owned()) }),
        _ => {}
    }
}

/// 視窗按鈕與命令列都走這裡
pub fn act(gui: &Gui, action: Request) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    if !gui.enabled(PLUGIN) {
        return gui.say(tr("The terminal extension was removed"));
    }
    match action {
        Request::Show { id } => show(gui, id),
        Request::New { directory } => create(gui, directory),
        Request::Run { directory, script, session } => run(gui, &window, &directory, script, session),
        Request::Close { id } => close(gui, &window, id),
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    if let Err(problem) = terminals::forget_sessions(&gui.context.borrow()) {
        gui.say(&problem.to_string());
    }
    let page = window.global::<Page<'_>>();
    let moving = Rc::clone(gui);
    page.on_moved(move || {
        if let Some(shown) = moving.window.upgrade() {
            settle(&moving, &shown);
        }
    });
    let filling = Rc::clone(gui);
    page.on_output(move || pump(&filling));
    let acting = Rc::clone(gui);
    page.on_act(move |name| match name.as_str() {
        "new" => act(&acting, Request::New { directory: PathBuf::new() }),
        "close" => act(&acting, Request::Close { id: None }),
        _ => {
            if let Some(shown) = acting.window.upgrade() {
                external(&acting, &shown.global::<Page<'_>>().get_current());
            }
        }
    });
}
