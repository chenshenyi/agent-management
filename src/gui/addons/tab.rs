//! 外部 plugin 的右側欄分頁：內容由 plugin 交（輸入框與一串列），主程式畫。點一列、改輸入框就再問一次；
//! plugin 可以請主程式在中間欄打開分頁那個資料夾裡的檔案。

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
use super::super::main::view::list;
use super::super::ui::{AppWindow, ExternalTab, Inspector};
use super::super::{Gui, inspector};
use super::{Done, host, installed, market, rows};
use am_core::locale::tr;
use am_market::external::Extension;
use am_plugin::{Method, Query, Response};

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
    queue: RefCell<VecDeque<(String, Query)>>,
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
}

/// 回答說還沒做完時多久後再問
const AGAIN: Duration = Duration::from_millis(150);

/// 慢的分頁（大 repo 的 git 狀態）隔多少倍的讀取時間才重讀一次
const IDLE_FACTOR: u32 = 4;

/// 內建的分頁，照右側欄上的順序
pub const BUILTIN_TABS: [&str; 9] =
    ["files", "search", "git", "github", "gitlab", "todo", "quick", "approval", "snapshots"];

impl Debug for State {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("State")
    }
}

/// 右側欄上的分頁按鈕：啟用中、貢獻分頁的 plugin
pub fn buttons(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let context = gui.context.borrow().clone();
    let config = &context.config;
    let all = installed(gui);
    let found: Vec<ExternalTab> = all
        .iter()
        .filter(|one| one.manifest.contributes.contains(&Extension::Tab) && market::active(&context, &all, one))
        .map(|one| ExternalTab { id: one.manifest.name.as_str().into(), title: one.manifest.title.as_str().into() })
        .collect();
    let page = window.global::<Inspector<'_>>();
    let current = page.get_external_tab();
    // 內建的分頁 plugin（待辦）不在市集裝的清單裡，看有沒有啟用
    let builtin = gui.addons.builtins.get(current.as_str()).is_some();
    // 改動分頁只有選到 session 時才有
    let needs_session = current == "snapshots" && super::super::main::events::selected_session(gui).is_none();
    let alive = if builtin {
        config.enabled(current.as_str()) && !needs_session
    } else {
        found.iter().any(|one| one.id == current)
    };
    let gone = !current.is_empty() && !alive;
    page.set_external_tabs(list(found.clone()));
    // 目前的分頁沒了（移除、停用、不是 session 了）或還沒有分頁：換成取代它的 plugin，沒有就第一個還在的內建分頁
    if gone || current.is_empty() {
        let replacement = installed(gui)
            .into_iter()
            .find(|one| {
                one.manifest.replaces.as_deref() == Some(current.as_str())
                    && !config.enabled(current.as_str())
                    && found.iter().any(|tab| tab.id == one.manifest.name.as_str())
            })
            .map(|one| one.manifest.name);
        let session = super::super::main::events::selected_session(gui).is_some();
        let first = BUILTIN_TABS.iter().find(|name| config.enabled(name) && (**name != "snapshots" || session));
        let next = replacement.or_else(|| first.map(|name| (*name).to_owned())).unwrap_or_default();
        if next != current.as_str() {
            select(gui, &next);
        }
    }
}

/// 切到某個外部分頁
pub fn select(gui: &Gui, name: &str) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    page.set_right_open(true);
    page.set_external_tab(name.into());
    refresh(gui, None, None);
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

/// 語言換了：按鈕的名稱重填，記著的舊回答不能再用
pub fn relabel(gui: &Gui) {
    gui.addons.tab.cache.borrow_mut().clear();
    buttons(gui);
    refresh(gui, None, None);
}

/// 分頁開著時照目前的資料夾重問；`item` 是剛點的那一列，`action` 是列上或底部的動作（`submit` 是 Enter）
pub fn refresh(gui: &Gui, item: Option<String>, action: Option<String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let name = page.get_external_tab().to_string();
    let directory = gui.inspector.borrow().directory();
    let tab = &gui.addons.tab;
    let Some(directory) = directory.filter(|_| !name.is_empty()) else {
        tab.shown.replace(None);
        tab.queue.borrow_mut().clear();
        page.set_external_rows(ModelRc::default());
        return;
    };
    let session = super::super::main::events::selected_session(gui).map(|one| one.id);
    let key = (name.clone(), directory.clone(), session.clone().filter(|_| name == "snapshots"));
    if tab.shown.borrow().as_ref() != Some(&key) {
        // 換了 plugin 或資料夾：舊的內容、輸入與排隊的請求先清掉，還在跑的那個回來時丟掉
        tab.shown.replace(Some(key.clone()));
        tab.token.set(tab.token.get().wrapping_add(1));
        tab.queue.borrow_mut().clear();
        tab.input.borrow_mut().clear();
        tab.typed.take();
        page.set_external_input(SharedString::default());
        page.set_external_rows(ModelRc::default());
        let cached = tab.cache.borrow().get(&key).cloned();
        if let Some(mut found) = cached {
            page.set_external_note(SharedString::default());
            draw(gui, &page, &mut found);
        }
    }
    let passive = item.is_none() && action.is_none();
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
        if passive && queue.back().is_some_and(|(_, last)| last.item.is_none() && last.action.is_none()) {
            queue.pop_back();
        }
        queue.push_back((name, query));
    }
    pump(gui);
}

/// 對話框回來的動作：`input` 是使用者填的名稱（確認對話框是空的）
pub fn act_with_input(gui: &Gui, item: Option<String>, action: String, input: String) {
    gui.addons.tab.input.replace(input);
    refresh(gui, item, Some(action));
    gui.addons.tab.input.borrow_mut().clear();
}

/// 對一個內建分頁 plugin 做一個動作（命令列用）：做完分頁開著就重畫
pub fn act_builtin(gui: &Gui, name: &str, action: &str) {
    let Some(plugin) = gui.addons.builtins.get(name) else {
        return;
    };
    let Some(directory) = gui.inspector.borrow().directory() else {
        return;
    };
    let query = Query { directory: Some(directory), action: Some(action.to_owned()), ..Query::default() };
    drop(host::call(&plugin, Method::Tab, &query));
    let open = gui.window.upgrade().is_some_and(|window| window.global::<Inspector<'_>>().get_external_tab() == name);
    if open {
        refresh(gui, None, None);
    }
}

/// 送出排隊的請求：同一個 plugin 一次只有一個在跑（它本來就一次做一件事），不同的 plugin 可以同時跑，
/// 切到別的分頁不必等上一個分頁慢的請求做完
fn pump(gui: &Gui) {
    let tab = &gui.addons.tab;
    loop {
        let next = {
            let busy = tab.inflight.borrow();
            let mut queue = tab.queue.borrow_mut();
            let at = queue.iter().position(|(name, _)| !busy.contains(name));
            at.and_then(|index| queue.remove(index))
        };
        let Some((name, query)) = next else {
            return;
        };
        let pool = Arc::clone(&gui.addons.pool);
        let context = gui.context.borrow().clone();
        // 內建的（待辦、改動）直接用；其他是市集裝的
        let plugin = if let Some(builtin) = gui.addons.builtins.get(&name) {
            builtin
        } else {
            let Some(found) = installed(gui).into_iter().find(|one| one.manifest.name == name) else {
                continue;
            };
            host::external(context, found, Arc::clone(&pool))
        };
        tab.inflight.borrow_mut().insert(name.clone());
        tab.started.set(Some(Instant::now()));
        let token = tab.token.get();
        let sender = gui.addons.results.0.clone();
        drop(thread::spawn(move || {
            let began = Instant::now();
            let answer = host::call(&plugin, Method::Tab, &query);
            // 接收端關閉代表視窗已經關了
            drop(sender.send(Done::Tab(name.clone(), token, began.elapsed(), Box::new(answer))));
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

pub fn answered(gui: &Gui, name: &str, token: u64, spent: Duration, answer: Result<Response, String>) {
    let tab = &gui.addons.tab;
    tab.inflight.borrow_mut().remove(name);
    tab.spent.borrow_mut().insert(name.to_owned(), spent);
    pump(gui);
    if token != tab.token.get() {
        return;
    }
    apply(gui, answer);
}

fn apply(gui: &Gui, answer: Result<Response, String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let mut found = match answer {
        Ok(found) => found,
        Err(problem) => {
            page.set_external_note(problem.into());
            return;
        }
    };
    page.set_external_note(mem::take(&mut found.message).into());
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
    if let Some(confirm) = found.confirm.take() {
        let title = if confirm.title.is_empty() { tr("Confirm").to_owned() } else { confirm.title };
        let label = if confirm.label.is_empty() { title.clone() } else { confirm.label };
        let texts = [title.as_str(), confirm.text.as_str(), confirm.warning.as_str(), label.as_str()];
        dialogs::ask_confirm(gui, &window, texts, Confirm::Plugin { action: confirm.action, item: confirm.item });
    }
    if let Some(prompt) = found.prompt.take() {
        let then = Prompt::Plugin { action: prompt.action, item: prompt.item };
        dialogs::ask_name(gui, &window, &prompt.title, &prompt.value, then);
    }
    if let Some(choose) = found.choose.take() {
        dialogs::ask_choice(gui, &window, choose);
    }
    if found.reload {
        inspector::reload_view(gui);
    }
    let directory = gui.addons.tab.shown.borrow().as_ref().map(|(_, directory, _)| directory.clone());
    if let Some(show) = found.show {
        if show.diff {
            inspector::show_change(gui, show.path, show.staged);
        } else {
            inspector::show_commit_at(gui, show.commit, show.path);
        }
    }
    for moved in &found.moved {
        if let Some(base) = directory.as_deref() {
            inspector::follow_moved(gui, base, &moved.from, Some(moved.to.as_str()).filter(|to| !to.is_empty()));
        }
    }
    if let Some(open) = found.open
        && let Some(file) = directory.and_then(|top| inside(&top, &open.path))
    {
        inspector::show_file(gui, &file, open.line);
    }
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
    let picking = Rc::clone(gui);
    page.on_external_pick(move |id| refresh(&picking, Some(id.to_string()), None));
    let splitting = Rc::clone(gui);
    page.on_external_split_done(move |percent| refresh(&splitting, None, Some(format!("split:{percent}"))));
    let dropping = Rc::clone(gui);
    page.on_external_drop(move |from, index| {
        // 落在哪一列：超出清單就是根目錄
        let row = usize::try_from(index)
            .ok()
            .and_then(|at| dropping.window.upgrade()?.global::<Inspector<'_>>().get_external_rows().row_data(at));
        dropping.addons.tab.drop_target.replace(Some(row.map_or_else(String::new, |one| one.id.to_string())));
        refresh(&dropping, Some(from.to_string()), Some("move".to_owned()));
    });
    let acting = Rc::clone(gui);
    page.on_external_act(move |row, action| {
        flush(&acting);
        let row = Some(row.to_string()).filter(|id| !id.is_empty());
        refresh(&acting, row, Some(action.to_string()));
    });
    let submitting = Rc::clone(gui);
    page.on_external_submit(move |text| {
        submitting.addons.tab.typing.stop();
        submitting.addons.tab.input.replace(text.to_string());
        refresh(&submitting, None, Some("submit".to_owned()));
        submitting.addons.tab.input.borrow_mut().clear();
    });
    let editing = Rc::clone(gui);
    page.on_external_field(move |id, text, submit| {
        let name = format!("set:{id}");
        if submit || editing.addons.tab.typed.borrow().as_ref().is_some_and(|other| *other != name) {
            flush(&editing);
        }
        editing.addons.tab.input.replace(text.to_string());
        if submit {
            refresh(&editing, None, Some(format!("submit:{id}")));
        } else {
            let later = Rc::clone(&editing);
            editing.addons.tab.typed.replace(Some(name));
            editing.addons.tab.typing.start(slint::TimerMode::SingleShot, TYPING, move || flush(&later));
        }
    });
    let choosing = Rc::clone(gui);
    page.on_external_select(move |name| select(&choosing, &name));
    let typing = Rc::clone(gui);
    page.on_external_typed(move |text| {
        typing.addons.tab.input.replace(text.to_string());
        let later = Rc::clone(&typing);
        typing.addons.tab.typing.start(slint::TimerMode::SingleShot, TYPING, move || refresh(&later, None, None));
    });
}
