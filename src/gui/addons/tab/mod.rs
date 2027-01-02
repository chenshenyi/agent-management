//! 右側欄的分頁：一個分頁是一疊功能，每個功能的內容由它的 plugin 交（輸入框與一串列），主程式畫。
//! 點一列、改輸入框就再問那一個功能一次；plugin 可以請主程式在中間欄打開分頁那個資料夾裡的檔案。
//! 有哪些功能在 `place`，怎麼疊在 `stack`，畫面上的那幾個在 `panes`，各自的狀態在 `live`。

mod bar;
mod heights;
mod input;
mod leads;
mod live;
mod menu;
pub mod order;
pub mod panes;
mod place;
mod request;
mod stack;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::{self, Debug, Formatter};
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, Model as _, Timer};

use super::super::chrome::said::{self, Tone};
use super::super::dialogs::{self, Confirm, Prompt};
use super::super::ui::{AppWindow, Dialogs, Inspector};
use super::super::{Gui, inspector, refer};
use super::{Done, host, installed, rows};
use crate::actions::plugins as market;
use crate::model::panel::TabRow;
use crate::model::panel::groups::Groups;
use am_core::locale::tr;
use am_device::Platform;
use am_forge::Forge;
use am_plugin::{Method, Query, Response};
pub use bar::Choices;
pub use input::bind;
use live::{Key, Live, Lives};
use place::Fit;
pub use place::{choose, every, follow, found_devices, found_hosts, jump, look_up, relabel, settle};
pub use request::Kind;
use request::{Request, clicked};

/// 請求在跑時多久收一次結果：等定時工作的話，切分頁會慢上一拍
const DELIVERY: Duration = Duration::from_millis(10);

/// 收合著也要定時問的功能：標題上寫著它的結果（跟父分支差幾個檔案、會不會衝突）
const PEEKED: [&str; 1] = ["compare"];

#[derive(Default)]
pub struct State {
    /// 每個功能在畫面上的狀態
    lives: Lives,
    /// 改動（回合）上一次的回答：切回來先照它畫，新的回來再換掉（重算要開好幾次 git）
    cache: RefCell<BTreeMap<Key, Response>>,
    /// 請求在跑時收結果
    delivery: Timer,
    /// 一個 plugin 同時只有一個請求在跑；其他排隊：動作一個都不丟，單純重讀只留最新一個
    inflight: RefCell<BTreeSet<String>>,
    queue: RefCell<VecDeque<Request>>,
    /// 使用者選的功能；它停用時畫面上是別的
    pub wanted: RefCell<String>,
    /// 現在有的分頁，照畫面上的順序
    offers: RefCell<Vec<bar::Offer>>,
    pub choices: RefCell<Choices>,
    /// 使用者改過的排法；空的照預設
    pub groups: RefCell<Groups>,
    /// 使用者展開、收合過的功能，與拖過的高度
    pub open: RefCell<BTreeMap<String, bool>>,
    pub weights: RefCell<BTreeMap<String, u16>>,
    /// 正在拖功能之間的線
    pulling: stack::Pulling,
    /// 查過的 repo（根目錄）的 remote 在哪幾家
    hosts: RefCell<BTreeMap<PathBuf, Vec<Forge>>>,
    /// 查過的資料夾能用哪些裝置
    devices: RefCell<BTreeMap<PathBuf, Vec<Platform>>>,
}

/// 回答說還沒做完時多久後再問
const AGAIN: Duration = Duration::from_millis(150);

/// 慢的分頁（大 repo 的 git 狀態）隔多少倍的讀取時間才重讀一次
const IDLE_FACTOR: u32 = 4;

impl Debug for State {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("State")
    }
}

#[cfg(test)]
impl State {
    /// 沒有請求在跑或在排
    pub fn idle(&self) -> bool {
        self.inflight.borrow().is_empty() && self.queue.borrow().is_empty()
    }
}

/// 命令列與拖曳、選單對分頁排法的改動
pub fn rearrange(gui: &Gui, change: TabRow) {
    match change {
        TabRow::Front { name, front } => bar::set_front(gui, &name, front),
        TabRow::Move { name, spot } => stack::relocate(gui, &name, &spot),
        TabRow::Stack { name, spot, whole } => stack::place(gui, &name, &spot, whole),
        TabRow::Open { name, open } => stack::set_open(gui, &name, open),
        TabRow::Share { name, percent } => stack::share(gui, &name, percent),
        TabRow::Reset => stack::reset(gui),
    }
}

/// 使用者選了某個分頁：收著的側欄打開，並記住
pub fn select(gui: &Gui, name: &str) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    gui.addons.tab.wanted.replace(name.to_owned());
    window.global::<Inspector<'_>>().set_right_open(true);
    follow(gui);
}

fn with_page(gui: &Gui, body: impl FnOnce(&Inspector<'_>)) {
    if let Some(window) = gui.window.upgrade() {
        body(&window.global::<Inspector<'_>>());
    }
}

/// 中間欄換成一個功能的頁，並對它做一個動作
pub fn open_page(gui: &Gui, name: &str, action: String) {
    with_page(gui, |page| panes::open_page(page, name));
    refresh(gui, name, None, Some(action));
}

/// 看得到內容的功能：目前分頁裡的，由上到下，與中間欄的頁
fn watched(gui: &Gui) -> Vec<String> {
    let mut found = Vec::new();
    with_page(gui, |page| {
        let panes = page.get_panes();
        let shown = panes.iter().filter(|one| one.open || PEEKED.contains(&one.id.as_str()));
        found = shown.map(|one| one.id.to_string()).collect();
    });
    found.extend(inspector::page_shown(gui));
    found
}

/// 重讀目前分頁的每一個功能
pub fn reread(gui: &Gui) {
    for name in watched(gui) {
        refresh(gui, &name, None, None);
    }
}

/// 定時重讀。內建的跟著（agent 隨時會改檔案、加待辦）；搜尋自己邊找邊更新，外部的在切換資料夾、點擊與打字時才更新。
/// 上一次花的時間乘 [`IDLE_FACTOR`] 還沒到就不讀，慢的不會一直占著背景
pub fn poll(gui: &Gui) {
    for name in watched(gui) {
        let live = gui.addons.tab.lives.of(&name);
        let resting = live.started.get().is_some_and(|at| at.elapsed() < live.spent.get().saturating_mul(IDLE_FACTOR));
        if name != "search" && gui.addons.is_builtin(&name) && !resting {
            refresh(gui, &name, None, None);
        }
    }
}

/// 照目前的資料夾重問一個功能；`item` 是剛點的那一列，`action` 是列上或底部的動作（`submit` 是 Enter）
pub fn refresh(gui: &Gui, name: &str, item: Option<String>, action: Option<String>) {
    let kind = if item.is_none() && action.is_none() { Kind::Reread } else { Kind::Act };
    send(gui, name, kind, item, action);
}

fn send(gui: &Gui, name: &str, mut kind: Kind, item: Option<String>, action: Option<String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let tab = &gui.addons.tab;
    let directory = gui.inspector.borrow().directory();
    let Some(directory) = directory.filter(|_| panes::get(&page, name).is_some()) else {
        return;
    };
    let live = tab.lives.of(name);
    let session = super::super::main::events::selected_session(gui).map(|one| one.id);
    let key = (directory.clone(), session.clone().filter(|_| name == "snapshots"));
    if live.shown.borrow().as_ref() != Some(&key) {
        // 換了資料夾：舊的內容、輸入與排隊的請求先清掉，還在跑的那個回來時丟掉
        live.reset(Some(key.clone()));
        abandon(tab, name);
        panes::clear(&page, name, "");
        let cached = tab.cache.borrow().get(&key).filter(|_| name == "snapshots").cloned();
        if let Some(mut found) = cached {
            draw(gui, &page, name, &live, &mut found);
        }
    }
    match place::fit(gui, name) {
        Fit::Yes => {}
        Fit::Waiting => return,
        Fit::No(reason) => {
            abandon(tab, name);
            return panes::clear(&page, name, &reason);
        }
    }
    let query = Query {
        directory: Some(directory),
        input: Some(live.input.borrow().clone()),
        item,
        action,
        session,
        target: live.drop_target.take(),
        ..Query::default()
    };
    {
        let mut queue = tab.queue.borrow_mut();
        // 這個功能排著的最後一個也只是重讀的話換成這個新的（比較新）；動作不能被換掉
        let last = queue.iter().rposition(|one| one.name == name);
        if kind.replaceable()
            && let Some(at) = last.filter(|at| queue.get(*at).is_some_and(|one| one.kind.replaceable()))
            && queue.remove(at).is_some_and(|one| one.kind == Kind::Typed)
        {
            kind = Kind::Typed;
        }
        queue.push_back(Request { name: name.to_owned(), query, kind, token: Some(live.token.get()) });
    }
    pump(gui);
}

/// 一個功能排著的都不做了，命令列要做的除外
fn abandon(tab: &State, name: &str) {
    tab.queue.borrow_mut().retain(|one| one.name != name || one.kind == Kind::Command);
}

/// 沒有資料夾可看，或還在看新選的資料夾有什麼：清掉上一個的內容
pub fn leave(gui: &Gui) {
    let tab = &gui.addons.tab;
    for (name, live) in tab.lives.all() {
        live.reset(None);
        live.fits.set(None);
        abandon(tab, &name);
        with_page(gui, |page| panes::clear(page, &name, ""));
    }
}

/// 對話框回來的動作：`input` 是使用者填的名稱（確認對話框是空的）
pub fn act_with_input(gui: &Gui, name: &str, item: Option<String>, action: String, input: String) {
    let live = gui.addons.tab.lives.of(name);
    live.input.replace(input);
    refresh(gui, name, item, Some(action));
    live.input.borrow_mut().clear();
}

/// 對一個內建功能做一個動作（命令列用）：跟其他請求一起在背景排隊，在畫面上就畫出來
pub fn act_builtin(gui: &Gui, name: &str, action: &str) {
    let Some(directory) = gui.inspector.borrow().directory() else {
        return;
    };
    let action = Some(action.to_owned());
    let shown = gui.window.upgrade().is_some_and(|window| panes::get(&window.global(), name).is_some());
    if shown {
        return send(gui, name, Kind::Command, None, action);
    }
    let query = Query { directory: Some(directory), action, ..Query::default() };
    let request = Request { name: name.to_owned(), query, kind: Kind::Command, token: None };
    gui.addons.tab.queue.borrow_mut().push_back(request);
    pump(gui);
}

/// 送出排隊的請求：同一個 plugin 一次只有一個在跑（它本來就一次做一件事），不同的 plugin 可以同時跑，
/// 切到別的分頁不必等上一個分頁慢的請求做完
fn pump(gui: &Gui) {
    let tab = &gui.addons.tab;
    loop {
        let next = {
            let busy = tab.inflight.borrow();
            let mut queue = tab.queue.borrow_mut();
            let at = queue.iter().position(|one| !busy.contains(&one.name));
            at.and_then(|index| queue.remove(index))
        };
        let Some(Request { name, query, kind, token }) = next else {
            return;
        };
        let pool = Arc::clone(&gui.addons.pool);
        let context = gui.context.borrow().clone();
        let acted = clicked(kind, query.action.as_deref());
        let effects = acted.then(|| context.clone());
        // 內建的（待辦、改動）直接用；其他是市集裝的
        let plugin = if let Some(builtin) = gui.addons.builtins.get(&name) {
            builtin
        } else {
            let Some(found) = installed(gui).iter().find(|one| one.manifest.name == name).cloned() else {
                continue;
            };
            host::external(context, found, Arc::clone(&pool))
        };
        tab.inflight.borrow_mut().insert(name.clone());
        tab.lives.of(&name).started.set(Some(Instant::now()));
        let sender = gui.addons.results.0.clone();
        drop(thread::spawn(move || {
            let began = Instant::now();
            let mut answer = host::call(&plugin, Method::Tab, &query);
            if let (Some(acting), Ok(found)) = (effects, &mut answer)
                && let Err(problem) = market::perform(&acting, found)
            {
                found.message = problem.to_string();
            }
            // 接收端關閉代表視窗已經關了
            let about = Asked { name: name.clone(), token, kind, acted, spent: began.elapsed() };
            drop(sender.send(Done::Tab(about, Box::new(answer))));
            pool.finish(&name);
        }));
        deliver(gui);
    }
}

/// 有請求在跑就一直收，收完停下
fn deliver(gui: &Gui) {
    let timer = &gui.addons.tab.delivery;
    if timer.running() {
        return;
    }
    let me = Weak::clone(&gui.me);
    timer.start(slint::TimerMode::Repeated, DELIVERY, move || {
        let Some(strong) = me.upgrade() else {
            return;
        };
        super::apply(&strong);
        if strong.addons.tab.inflight.borrow().is_empty() {
            strong.addons.tab.delivery.stop();
        }
    });
}

/// 畫出回答裡的內容（不含要主程式做的事）
fn draw(gui: &Gui, page: &Inspector<'_>, name: &str, live: &Live, found: &mut Response) {
    if let Some((directory, _)) = live.shown.borrow().as_ref() {
        let kinds = installed(gui).iter().find(|one| one.manifest.name == *name).map(|one| one.manifest.refers.clone());
        refer::anchor(found, directory, gui.addons.is_builtin(name), &kinds.unwrap_or_default());
    }
    panes::edit(page, name, |pane| {
        rows::fill(pane, found);
        // 第一次打開時欄位整組換上，之後只照回答更新
        let (upper, below) = (mem::take(&mut found.fields), mem::take(&mut found.below));
        if rows::fields(pane, upper, below, !live.filled.get()) {
            live.filled.set(true);
        }
    });
    if page.get_page().id == name {
        inspector::page_filled(gui);
    }
}

/// 請求打開的檔案一定要在分頁的資料夾裡
fn inside(directory: &Path, relative: &str) -> Option<PathBuf> {
    let file = fs::canonicalize(directory.join(relative)).ok()?;
    let top = fs::canonicalize(directory).ok()?;
    (file.starts_with(top) && file.is_file()).then_some(file)
}

/// 回答是哪一個請求的
#[derive(Debug)]
pub struct Asked {
    name: String,
    token: Option<u64>,
    kind: Kind,
    /// 使用者按下或送出的，不是重讀
    acted: bool,
    spent: Duration,
}

pub fn answered(gui: &Gui, asked: &Asked, answer: Result<Response, String>) {
    let tab = &gui.addons.tab;
    let name = asked.name.as_str();
    tab.inflight.borrow_mut().remove(name);
    // 後面還排著剛拖完的分隔線：這個回答裡的位置是拖之前的，照它畫線會跳回去
    let dragged = tab.queue.borrow().iter().any(|one| one.name == name && one.places_line());
    pump(gui);
    let live = tab.lives.of(name);
    live.spent.set(asked.spent);
    // 別的功能可能畫著同一份東西（commit 之後的歷史、切換分支之後的改動）
    let changed = asked.acted || answer.as_ref().is_ok_and(|found| found.reload);
    if asked.token == Some(live.token.get()) {
        live.note.borrow_mut().take(asked.kind, !gui.addons.is_builtin(name), &answer);
        speak(gui, name, &live, asked.kind, answer.as_ref().is_ok_and(blank));
        apply(gui, name, &live, answer.map(|found| if dragged { Response { split: 0, ..found } } else { found }));
    }
    if changed {
        for other in watched(gui).iter().filter(|one| *one != name && gui.addons.is_builtin(one)) {
            refresh(gui, other, None, None);
        }
    }
}

/// 要使用者確認、輸入或挑一個的對話框；回來時送給同一個功能
fn ask(gui: &Gui, window: &AppWindow, name: &str, found: &mut Response) {
    let of = || name.to_owned();
    if let Some(confirm) = found.confirm.take() {
        let title = if confirm.title.is_empty() { tr("Confirm").to_owned() } else { confirm.title };
        let label = if confirm.label.is_empty() { title.clone() } else { confirm.label };
        let texts = [title.as_str(), confirm.text.as_str(), confirm.warning.as_str(), label.as_str()];
        let then = Confirm::Plugin { name: of(), action: confirm.action, item: confirm.item };
        dialogs::ask_confirm(gui, window, texts, then);
        window.global::<Dialogs<'_>>().set_confirm_safe(confirm.safe);
    }
    if let Some(prompt) = found.prompt.take() {
        let then = Prompt::Plugin { name: of(), action: prompt.action, item: prompt.item };
        dialogs::ask_name(gui, window, &prompt.title, &prompt.value, then);
    }
    if let Some(choose) = found.choose.take() {
        dialogs::ask_choice(gui, window, name, choose);
    }
    if let Some(asked) = found.files.take() {
        leads::pick_files(gui, name, asked);
    }
}

/// 分頁裡什麼都不會有
const fn blank(found: &Response) -> bool {
    found.rows.is_empty()
        && found.lower.is_empty()
        && found.lines.is_empty()
        && found.fields.is_empty()
        && found.below.is_empty()
}

/// 動作的結果說在狀態列，重讀沒讀到的原因寫在分頁裡。重讀時還是同一句就不再說，收掉的才不會又跑出來
fn speak(gui: &Gui, name: &str, live: &Live, kind: Kind, empty: bool) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let note = live.note.borrow();
    panes::edit(&window.global::<Inspector<'_>>(), name, |pane| pane.note = note.inside(empty).into());
    let (tone, said) = if empty { (Tone::Note, "") } else { note.said() };
    let before = live.told.replace(said.to_owned());
    if kind == Kind::Reread && before == said {
        return;
    }
    if said.is_empty() {
        said::clear_from(&window, name);
    } else {
        said::put(&window, name, tone, said);
    }
}

fn apply(gui: &Gui, name: &str, live: &Rc<Live>, answer: Result<Response, String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let Ok(mut found) = answer else {
        return;
    };
    let shown = live.shown.borrow().clone();
    if let Some(key) = shown.clone().filter(|_| name == "snapshots") {
        gui.addons.tab.cache.borrow_mut().insert(key, found.clone());
    }
    draw(gui, &page, name, live, &mut found);
    if found.pending {
        let (later, of) = (Weak::clone(&gui.me), name.to_owned());
        live.again.start(slint::TimerMode::SingleShot, AGAIN, move || {
            if let Some(strong) = later.upgrade() {
                refresh(&strong, &of, None, None);
            }
        });
    }
    ask(gui, &window, name, &mut found);
    if found.reload {
        inspector::reload_view(gui);
    }
    leads::follow(gui, shown.map(|(directory, _)| directory), found);
}
