//! 外部 plugin 的右側欄分頁：內容由 plugin 交（輸入框與一串列），主程式畫。點一列、改輸入框就再問一次；
//! plugin 可以請主程式在中間欄打開分頁那個資料夾裡的檔案。現在有哪些分頁在 `place`。

mod bar;
mod leads;
pub mod order;
mod place;
mod request;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::{self, Debug, Formatter};
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, Timer};

use super::super::dialogs::{self, Confirm, Prompt};
use super::super::ui::{AppWindow, Inspector};
use super::super::{Gui, inspector, refer};
use super::{Done, host, installed, rows};
use crate::actions::plugins as market;
use crate::model::panel::TabRow;
use am_core::locale::tr;
use am_device::Platform;
use am_forge::Forge;
use am_plugin::{Method, Query, Response};
pub use bar::Choices;
use bar::set_front;
pub use place::{choose, every, follow_reviews, found_devices, found_hosts, jump, look_up, relabel, settle};
pub use request::Kind;
use request::{Note, Request, clicked};

/// 打字停多久才問
const TYPING: Duration = Duration::from_millis(250);

/// 請求在跑時多久收一次結果：等定時工作的話，切分頁會慢上一拍
const DELIVERY: Duration = Duration::from_millis(10);

/// 分頁畫面的內容屬於誰：plugin、資料夾，改動分頁再加 session
type Key = (String, PathBuf, Option<String>);

#[derive(Default)]
pub struct State {
    /// 目前畫面上是哪個 plugin、哪個資料夾的內容
    shown: RefCell<Option<Key>>,
    /// 改動分頁上一次的回答：切回來先照它畫，新的回來再換掉（重算要開好幾次 git）
    cache: RefCell<BTreeMap<Key, Response>>,
    /// 請求在跑時收結果
    delivery: Timer,
    input: RefCell<String>,
    /// 換了分頁或資料夾就加一：舊的回答回來時丟掉
    token: Cell<u64>,
    /// 同時只有一個請求在跑（plugin 本來就一次做一件事）；其他排隊：動作一個都不丟，單純重讀只留最新一個
    inflight: RefCell<BTreeSet<String>>,
    queue: RefCell<VecDeque<Request>>,
    /// 分頁上的那句話
    note: RefCell<Note>,
    /// 上一個請求什麼時候開始、花了多久：定時重讀太慢時拉長間隔
    started: Cell<Option<Instant>>,
    spent: RefCell<BTreeMap<String, Duration>>,
    typing: Timer,
    /// 打了還沒送出去的欄位：按按鈕或換欄位時先送，才不會漏掉最後幾個字
    typed: RefCell<Option<String>>,
    /// 下一個請求的拖放落點（列的代號）
    drop_target: RefCell<Option<String>>,
    /// 稍後再問一次（回答說還沒做完）
    again: Timer,
    /// 欄位的內容已經放進輸入框的是哪個分頁、資料夾（之後輸入框以使用者打的為準）
    fields_for: RefCell<Option<Key>>,
    /// 使用者選的分頁；選到的地方沒有它時，畫面上是別的
    pub wanted: RefCell<String>,
    /// 選到的地方有哪些分頁，與使用者要哪些露在外面
    offers: RefCell<Vec<bar::Offer>>,
    pub choices: RefCell<Choices>,
    /// 使用者移動過的分頁順序；空的照預設（`order`）
    pub order: RefCell<Vec<String>>,
    /// 查過的 repo（根目錄）的 remote 在哪幾家
    hosts: RefCell<BTreeMap<PathBuf, Vec<Forge>>>,
    /// 查過的資料夾能用哪些裝置
    devices: RefCell<BTreeMap<PathBuf, Vec<Platform>>>,
    /// 最近一次查好的；下一個 repo 還沒查好時先照它
    last_hosts: RefCell<Vec<Forge>>,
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

/// 命令列對分頁列的改動
pub fn rearrange(gui: &Gui, change: TabRow) {
    match change {
        TabRow::Front { name, front } => set_front(gui, &name, front),
        TabRow::Move { name, spot } => order::place(gui, &name, &spot),
        TabRow::Reset => order::reset(gui),
    }
}

/// 使用者選了某個分頁：收著的側欄打開，並記住
pub fn select(gui: &Gui, name: &str) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    gui.addons.tab.wanted.replace(name.to_owned());
    window.global::<Inspector<'_>>().set_right_open(true);
    show(gui, name);
}

/// 畫面換到某個分頁
fn show(gui: &Gui, name: &str) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Inspector<'_>>().set_external_tab(name.into());
        bar::arrange(gui);
        refresh(gui, None, None);
    }
}

/// 定時重讀：上一次花的時間乘 [`IDLE_FACTOR`] 還沒到就不讀，慢的分頁不會一直占著背景
pub fn poll(gui: &Gui) {
    let tab = &gui.addons.tab;
    let name =
        gui.window.upgrade().map_or_default(|window| window.global::<Inspector<'_>>().get_external_tab().to_string());
    let spent = tab.spent.borrow().get(&name).copied().unwrap_or_default();
    if tab.started.get().is_some_and(|at| at.elapsed() < spent.saturating_mul(IDLE_FACTOR)) {
        return;
    }
    refresh(gui, None, None);
}

/// 分頁開著時照目前的資料夾重問；`item` 是剛點的那一列，`action` 是列上或底部的動作（`submit` 是 Enter）
pub fn refresh(gui: &Gui, item: Option<String>, action: Option<String>) {
    let kind = if item.is_none() && action.is_none() { Kind::Reread } else { Kind::Act };
    send(gui, kind, item, action);
}

fn send(gui: &Gui, mut kind: Kind, item: Option<String>, action: Option<String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let name = page.get_external_tab().to_string();
    let directory = gui.inspector.borrow().directory();
    let tab = &gui.addons.tab;
    let Some(directory) = directory.filter(|_| !name.is_empty()) else {
        return leave(gui);
    };
    let session = super::super::main::events::selected_session(gui).map(|one| one.id);
    let key = (name.clone(), directory.clone(), session.clone().filter(|_| name == "snapshots"));
    if tab.shown.borrow().as_ref() != Some(&key) {
        // 換了 plugin 或資料夾：舊的內容、輸入與排隊的請求先清掉，還在跑的那個回來時丟掉
        tab.shown.replace(Some(key.clone()));
        tab.token.set(tab.token.get().wrapping_add(1));
        abandon(tab);
        tab.input.borrow_mut().clear();
        tab.typed.take();
        tab.note.take();
        page.set_external_note(SharedString::default());
        page.set_external_input(SharedString::default());
        page.set_external_rows(ModelRc::default());
        let cached = tab.cache.borrow().get(&key).cloned();
        if let Some(mut found) = cached {
            draw(gui, &page, &mut found);
        }
    }
    let query = Query {
        directory: Some(directory),
        input: Some(tab.input.borrow().clone()),
        item,
        action,
        session,
        target: tab.drop_target.take(),
        ..Query::default()
    };
    {
        let mut queue = tab.queue.borrow_mut();
        // 排隊中最後一個也只是重讀的話換成這個新的（比較新）；動作不能被換掉
        if kind.replaceable()
            && let Some(last) = queue.pop_back_if(|last| last.kind.replaceable())
            && last.kind == Kind::Typed
        {
            kind = Kind::Typed;
        }
        queue.push_back(Request { name, query, kind, token: Some(tab.token.get()) });
    }
    pump(gui);
}

/// 排著的都不做了，命令列要做的除外
fn abandon(tab: &State) {
    tab.queue.borrow_mut().retain(|one| one.kind == Kind::Command);
}

/// 沒有資料夾可看，或還在看新選的資料夾有什麼：清掉上一個的內容
pub fn leave(gui: &Gui) {
    let tab = &gui.addons.tab;
    tab.shown.replace(None);
    abandon(tab);
    if let Some(window) = gui.window.upgrade() {
        window.global::<Inspector<'_>>().set_external_rows(ModelRc::default());
    }
}

/// 對話框回來的動作：`input` 是使用者填的名稱（確認對話框是空的）
pub fn act_with_input(gui: &Gui, item: Option<String>, action: String, input: String) {
    gui.addons.tab.input.replace(input);
    refresh(gui, item, Some(action));
    gui.addons.tab.input.borrow_mut().clear();
}

/// 對一個內建分頁 plugin 做一個動作（命令列用）：跟其他請求一起在背景排隊，分頁開著就畫出來
pub fn act_builtin(gui: &Gui, name: &str, action: &str) {
    let Some(directory) = gui.inspector.borrow().directory() else {
        return;
    };
    let action = Some(action.to_owned());
    let open = gui.window.upgrade().is_some_and(|window| window.global::<Inspector<'_>>().get_external_tab() == name);
    if open {
        return send(gui, Kind::Command, None, action);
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
        let effects = clicked(kind, query.action.as_deref()).then(|| context.clone());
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
        tab.started.set(Some(Instant::now()));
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
            let about = Asked { name: name.clone(), token, kind, spent: began.elapsed() };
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
fn draw(gui: &Gui, page: &Inspector<'_>, found: &mut Response) {
    page.set_external_placeholder(mem::take(&mut found.placeholder).into());
    if let Some((name, directory, _)) = gui.addons.tab.shown.borrow().as_ref() {
        let kinds = installed(gui).iter().find(|one| one.manifest.name == *name).map(|one| one.manifest.refers.clone());
        refer::anchor(found, directory, gui.addons.is_builtin(name), &kinds.unwrap_or_default());
    }
    rows::fill(page, found);
    fill_fields(gui, page, mem::take(&mut found.fields), mem::take(&mut found.below));
}

/// 請求打開的檔案一定要在分頁的資料夾裡
fn inside(directory: &Path, relative: &str) -> Option<PathBuf> {
    let file = fs::canonicalize(directory.join(relative)).ok()?;
    let top = fs::canonicalize(directory).ok()?;
    (file.starts_with(top) && file.is_file()).then_some(file)
}

/// 欄位：第一次打開這個分頁（資料夾）時整組換上，之後只照回答更新（見 [`rows::fields`]）
fn fill_fields(gui: &Gui, page: &Inspector<'_>, fields: Vec<am_plugin::Field>, below: Vec<am_plugin::Field>) {
    let key = gui.addons.tab.shown.borrow().clone();
    let first = *gui.addons.tab.fields_for.borrow() != key;
    if rows::fields(page, fields, below, first) {
        gui.addons.tab.fields_for.replace(key);
    }
}

/// 回答是哪一個請求的
#[derive(Debug)]
pub struct Asked {
    name: String,
    token: Option<u64>,
    kind: Kind,
    spent: Duration,
}

pub fn answered(gui: &Gui, asked: Asked, answer: Result<Response, String>) {
    let tab = &gui.addons.tab;
    tab.inflight.borrow_mut().remove(&asked.name);
    // 後面還排著剛拖完的分隔線：這個回答裡的位置是拖之前的，照它畫線會跳回去
    let dragged = tab.queue.borrow().iter().any(|one| one.name == asked.name && one.places_line());
    pump(gui);
    if asked.token == Some(tab.token.get()) {
        tab.note.borrow_mut().take(asked.kind, !gui.addons.is_builtin(&asked.name), &answer);
        apply(gui, answer.map(|found| if dragged { Response { split: 0, lower_split: 0, ..found } } else { found }));
    }
    tab.spent.borrow_mut().insert(asked.name, asked.spent);
}

/// 要使用者確認、輸入或挑一個的對話框
fn ask(gui: &Gui, window: &AppWindow, found: &mut Response) {
    if let Some(confirm) = found.confirm.take() {
        let title = if confirm.title.is_empty() { tr("Confirm").to_owned() } else { confirm.title };
        let label = if confirm.label.is_empty() { title.clone() } else { confirm.label };
        let texts = [title.as_str(), confirm.text.as_str(), confirm.warning.as_str(), label.as_str()];
        dialogs::ask_confirm(gui, window, texts, Confirm::Plugin { action: confirm.action, item: confirm.item });
    }
    if let Some(prompt) = found.prompt.take() {
        let then = Prompt::Plugin { action: prompt.action, item: prompt.item };
        dialogs::ask_name(gui, window, &prompt.title, &prompt.value, then);
    }
    if let Some(choose) = found.choose.take() {
        dialogs::ask_choice(gui, window, choose);
    }
}

fn apply(gui: &Gui, answer: Result<Response, String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    page.set_external_note(gui.addons.tab.note.borrow().shown().into());
    let Ok(mut found) = answer else {
        return;
    };
    let shown = gui.addons.tab.shown.borrow().clone();
    if let Some(key) = shown.filter(|(name, ..)| name == "snapshots") {
        gui.addons.tab.cache.borrow_mut().insert(key, found.clone());
    }
    draw(gui, &page, &mut found);
    if found.pending {
        let later = Weak::clone(&gui.me);
        gui.addons.tab.again.start(slint::TimerMode::SingleShot, AGAIN, move || {
            if let Some(strong) = later.upgrade() {
                refresh(&strong, None, None);
            }
        });
    }
    ask(gui, &window, &mut found);
    if found.reload {
        inspector::reload_view(gui);
    }
    let directory = gui.addons.tab.shown.borrow().as_ref().map(|(_, directory, _)| directory.clone());
    leads::follow(gui, directory, found);
}

/// 欄位裡打了還沒送的字現在就送
fn flush(gui: &Gui) {
    let tab = &gui.addons.tab;
    if let Some(name) = tab.typed.take() {
        tab.typing.stop();
        refresh(gui, None, Some(name));
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Inspector<'_>>();
    on!(gui, page, on_external_pick, |target, _shown, id| refresh(&target, Some(id.to_string()), None));
    on!(gui, page, on_external_split_done, |target, _shown, percent| refresh(
        &target,
        None,
        Some(format!("split:{percent}"))
    ));
    on!(gui, page, on_external_splits_done, |target, _shown, top, middle| refresh(
        &target,
        None,
        Some(format!("split:{top},{middle}"))
    ));
    on!(gui, page, on_external_drop, |target, shown, from, index| {
        // 落在哪一列：超出清單就是根目錄
        let row =
            usize::try_from(index).ok().and_then(|at| shown.global::<Inspector<'_>>().get_external_rows().row_data(at));
        target.addons.tab.drop_target.replace(Some(row.map_or_else(String::new, |one| one.id.to_string())));
        refresh(&target, Some(from.to_string()), Some("move".to_owned()));
    });
    on!(gui, page, on_external_act, |target, _shown, row, action| {
        if refer::row_action(&target, &action) {
            return;
        }
        flush(&target);
        let row = Some(row.to_string()).filter(|id| !id.is_empty());
        refresh(&target, row, Some(action.to_string()));
    });
    on!(gui, page, on_external_submit, |target, _shown, text| {
        target.addons.tab.typing.stop();
        target.addons.tab.input.replace(text.to_string());
        refresh(&target, None, Some("submit".to_owned()));
        target.addons.tab.input.borrow_mut().clear();
    });
    on!(gui, page, on_external_field, |target, _shown, id, text, submit| {
        let name = format!("set:{id}");
        if submit || target.addons.tab.typed.borrow().as_ref().is_some_and(|other| *other != name) {
            flush(&target);
        }
        target.addons.tab.input.replace(text.to_string());
        if submit {
            refresh(&target, None, Some(format!("submit:{id}")));
        } else {
            let later = Rc::clone(&target);
            target.addons.tab.typed.replace(Some(name));
            target.addons.tab.typing.start(slint::TimerMode::SingleShot, TYPING, move || flush(&later));
        }
    });
    on!(gui, page, on_external_select, |target, _shown, name| select(&target, &name));
    on!(gui, page, on_tab_front, |target, _shown, name, front| set_front(&target, &name, front));
    order::bind(window, gui);
    on!(gui, page, on_external_typed, |target, _shown, text| {
        target.addons.tab.input.replace(text.to_string());
        let later = Rc::clone(&target);
        target
            .addons
            .tab
            .typing
            .start(slint::TimerMode::SingleShot, TYPING, move || send(&later, Kind::Typed, None, None));
    });
}
