//! 視窗裡的 plugin：照各自的間隔在背景問它們，把回答放上狀態列與側欄卡片；加市集、安裝也在背景做。

pub mod filter;
mod host;
pub mod rows;
pub mod tab;
pub mod tabs;

use super::web;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Debug, Formatter};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Instant, SystemTime};

use slint::{ComponentHandle as _, SharedString};

use super::Gui;
use super::main::view::sync;
use super::settings::scan::Scanned;
use super::ui::{AppWindow, Extra, ExtraAction, Inspector, System};
use super::{inspector, restart, settings};
use crate::actions::Context;
use crate::actions::plugins::{self as market, Installed, Pool, Preview};
use am_market::external::Extension;
use am_plugin::{Jump, Method, Query, Response, Target};
use tabs::forge::mr;

/// 卡片上的一小段字與它的語意色
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipText {
    pub text: String,
    pub tone: String,
}

enum Done {
    /// plugin 的回答
    Answer(String, Method, Box<Result<Response, String>>),
    /// 分頁的回答
    Tab(tab::Asked, Box<Result<Response, String>>),
    /// 市集操作或安裝做完：給使用者看的一句話
    Changed(Result<String, String>),
    /// 語言掃描，或照它的結果安裝、解除安裝
    Scanned(Box<Scanned>),
}

/// 讀到的清單，與讀它時記號檔的修改時間
type Read = (Option<SystemTime>, Rc<[Installed]>);

#[derive(Debug)]
pub struct State {
    results: (Sender<Done>, Receiver<Done>),
    builtins: host::Builtins,
    /// 上次問的時間；問的期間不重問
    asked: RefCell<BTreeMap<(String, Method), Instant>>,
    busy: RefCell<BTreeSet<(String, Method)>>,
    statuses: RefCell<BTreeMap<String, Response>>,
    chips: RefCell<BTreeMap<String, BTreeMap<String, Vec<ChipText>>>>,
    /// 裝好的清單，與讀它時 `changed` 記號的修改時間；每秒只看一次修改時間
    installed: RefCell<Option<Read>>,
    /// 背景查詢最後一次的錯誤：plugin → 訊息
    errors: RefCell<BTreeMap<String, String>>,
    /// 側欄上的 repo 與 worktree
    targets: RefCell<Vec<Target>>,
    /// 彈出視窗目前是哪個 plugin 的
    opened: RefCell<String>,
    pub tab: tab::State,
    pub filter: filter::State,
    /// 常駐連線的行程
    pub pool: Arc<Pool>,
    /// 等使用者確認的安裝
    pub pending: RefCell<Option<Preview>>,
    /// 市集更新完要開書籤的安裝預覽
    pub offered: Cell<bool>,
    /// 市集操作或安裝進行中
    pub working: Cell<bool>,
}

impl Debug for Done {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Done")
    }
}

impl State {
    /// 這個名稱是不是內建的分頁 plugin
    pub fn is_builtin(&self, name: &str) -> bool {
        self.builtins.get(name).is_some()
    }

    pub fn new(context: &Context) -> Self {
        Self {
            results: mpsc::channel(),
            builtins: host::Builtins::new(context),
            asked: RefCell::default(),
            busy: RefCell::default(),
            statuses: RefCell::default(),
            installed: RefCell::default(),
            errors: RefCell::default(),
            chips: RefCell::default(),
            targets: RefCell::default(),
            opened: RefCell::default(),
            tab: tab::State::default(),
            filter: filter::State::default(),
            pool: Arc::default(),
            pending: RefCell::default(),
            offered: Cell::default(),
            working: Cell::default(),
        }
    }

    /// 卡片上要顯示的小字：資料夾 → 各 plugin 的字，照 plugin 名稱的順序
    pub fn chips(&self) -> BTreeMap<PathBuf, Vec<ChipText>> {
        let mut joined: BTreeMap<PathBuf, Vec<ChipText>> = BTreeMap::new();
        for found in self.chips.borrow().values() {
            for (path, chips) in found {
                joined.entry(PathBuf::from(path)).or_default().extend(chips.iter().cloned());
            }
        }
        joined
    }

    /// 這個 plugin 背景查詢最後一次為什麼失敗
    pub fn error(&self, name: &str) -> String {
        self.errors.borrow().get(name).cloned().unwrap_or_default()
    }

    pub fn set_targets(&self, targets: Vec<Target>) {
        self.targets.replace(targets);
    }
}

/// 在背景問一個 plugin；同一個問題還沒回來就不重問
fn ask(gui: &Gui, name: &str, plugin: host::Shared, method: Method, action: Option<String>) {
    let name = name.to_owned();
    let key = (name.clone(), method);
    if !gui.addons.busy.borrow_mut().insert(key.clone()) {
        return;
    }
    gui.addons.asked.borrow_mut().insert(key, Instant::now());
    let targets = match method {
        Method::Card => gui.addons.targets.borrow().clone(),
        Method::Filter => gui.addons.filter.targets(),
        Method::Statusbar | Method::Tab | Method::Action | Method::Command | Method::Refer | Method::Web => Vec::new(),
    };
    let query = Query { action, targets, ..Query::default() };
    let sender = gui.addons.results.0.clone();
    let pool = Arc::clone(&gui.addons.pool);
    drop(thread::spawn(move || {
        let answer = host::call(&plugin, method, &query);
        // 接收端關閉代表視窗已經關了
        drop(sender.send(Done::Answer(name.clone(), method, Box::new(answer))));
        pool.finish(&name);
    }));
}

/// 依名稱找啟用中或停用中的 plugin（內建的與裝好的）
fn find(gui: &Gui, name: &str) -> Option<host::Shared> {
    gui.addons.builtins.get(name).or_else(|| {
        let context = gui.context.borrow().clone();
        let plugin = market::by_name(&context).remove(name)?;
        Some(host::external(context, plugin, Arc::clone(&gui.addons.pool)))
    })
}

/// 在中間欄打開一個 MR；`url` 是它的網址
pub fn show_request(gui: &Gui, url: &str) {
    let Jump { tab, action } = mr::opens(url);
    inspector::show_page(gui, &tab, action);
}

/// 使用者按了某個 plugin 的動作
pub fn act(gui: &Gui, name: &str, action: &str) {
    if let Some(plugin) = find(gui, name) {
        ask(gui, name, plugin, Method::Action, Some(action.to_owned()));
    }
}

/// 到時間了就問
fn ask_when_due(gui: &Gui, name: &str, plugin: host::Shared, method: Method) {
    // 鎖著代表正在回答，下次再看
    let Ok(interval) = plugin.try_lock().map(|held| held.interval()) else {
        return;
    };
    let asked = gui.addons.asked.borrow().get(&(name.to_owned(), method)).copied();
    if asked.is_none_or(|at| at.elapsed() >= interval) {
        ask(gui, name, plugin, method, None);
    }
}

/// 裝好的 plugin；安裝或解除安裝過（視窗或命令列）才重讀
pub fn installed(gui: &Gui) -> Rc<[Installed]> {
    let context = gui.context.borrow();
    let stamp = fs::metadata(market::changed_marker(&context)).and_then(|one| one.modified()).ok();
    let mut cached = gui.addons.installed.borrow_mut();
    match cached.as_ref() {
        Some((seen, list)) if *seen == stamp => Rc::clone(list),
        _ => {
            let list: Rc<[Installed]> = market::installed(&context).into();
            *cached = Some((stamp, Rc::clone(&list)));
            web::extras(gui, &list);
            list
        }
    }
}

/// 語言換了或 plugin 裝過：清單重讀，每個 plugin 馬上重問
pub fn forget(gui: &Gui) {
    gui.addons.installed.replace(None);
    gui.addons.asked.borrow_mut().clear();
    restart::show(gui);
}

/// 語言換了：右側欄的分頁、狀態列與卡片重問
pub fn relabel(gui: &Gui) {
    forget(gui);
    tab::relabel(gui);
}

/// 移除的 GitHub、GitLab 忘掉上次問的時間：加回來馬上重問，不等下一輪
fn forget_removed_hosts(gui: &Gui, active: &[&str]) {
    let removed = |name: &str| market::HOSTS.contains(&name) && !active.contains(&name);
    gui.addons.asked.borrow_mut().retain(|(name, _), _| !removed(name));
}

/// 約每秒一次：該問的 plugin 問一下，停用或解除安裝的拿掉
pub fn poll(gui: &Gui) {
    tab::settle(gui);
    let all = installed(gui);
    let active = |extension: Extension| -> Vec<Installed> {
        let context = gui.context.borrow();
        all.iter()
            .filter(|one| one.manifest.contributes.contains(&extension) && market::active(&context, &all, one))
            .cloned()
            .collect()
    };
    // 不在用的 plugin（停用、解除安裝）的常駐行程收掉
    let names: Vec<String> = {
        let context = gui.context.borrow();
        all.iter().filter(|one| market::active(&context, &all, one)).map(|one| one.manifest.name.clone()).collect()
    };
    gui.addons.pool.keep_only(&names);
    let status = active(Extension::Statusbar);
    let cards = active(Extension::Card);
    let builtins: Vec<&str> = gui.addons.builtins.names().filter(|name| gui.enabled(name)).collect();
    forget_removed_hosts(gui, &builtins);
    // 「顯示 MR」沒開時不查（要連網）
    let show_mr = gui.window.upgrade().is_some_and(|window| window.global::<Inspector<'_>>().get_show_mr());
    let wanted_card = |name: &str| !market::HOSTS.contains(&name) || show_mr;
    let gone = {
        let mut statuses = gui.addons.statuses.borrow_mut();
        let mut chips = gui.addons.chips.borrow_mut();
        let before = (statuses.len(), chips.len());
        statuses
            .retain(|name, _| builtins.contains(&name.as_str()) || status.iter().any(|one| one.manifest.name == *name));
        chips.retain(|name, _| {
            let own = builtins.contains(&name.as_str()) && wanted_card(name);
            own || cards.iter().any(|one| one.manifest.name == *name)
        });
        before != (statuses.len(), chips.len())
    };
    if gone {
        show_statusbar(gui);
        gui.refresh();
    }
    let ready = !gui.addons.targets.borrow().is_empty();
    for name in builtins {
        let Some(plugin) = gui.addons.builtins.get(name) else {
            continue;
        };
        for &method in gui.addons.builtins.methods(name) {
            if method != Method::Card || (ready && wanted_card(name)) {
                ask_when_due(gui, name, Arc::clone(&plugin), method);
            }
        }
    }
    let cards = if ready { cards } else { Vec::new() };
    let wanted = status.into_iter().map(|one| (one, Method::Statusbar));
    filter::poll(gui);
    for (installed, method) in wanted.chain(cards.into_iter().map(|one| (one, Method::Card))) {
        let name = installed.manifest.name.clone();
        let plugin = host::external(gui.context.borrow().clone(), installed, Arc::clone(&gui.addons.pool));
        ask_when_due(gui, &name, plugin, method);
    }
}

fn show_statusbar(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let statuses = gui.addons.statuses.borrow();
    let system = window.global::<System<'_>>();
    let builtins: Vec<&str> = gui.addons.builtins.names().collect();
    // 裝的在左，內建的照固定順序在最右邊
    let outside = statuses.iter().filter(|(name, _)| !builtins.contains(&name.as_str()));
    let inside = builtins.iter().filter_map(|&name| statuses.get_key_value(name));
    let extras = outside.chain(inside).map(|(name, one)| Extra {
        id: name.as_str().into(),
        text: one.text.as_str().into(),
        active: one.active,
    });
    // 原地改：整個換掉的話，正在按的那一格會被重建
    sync(&system.get_extras(), extras.collect(), PartialEq::eq, |model| system.set_extras(model));
    show_popup(&window, statuses.get(gui.addons.opened.borrow().as_str()));
}

fn show_popup(window: &AppWindow, found: Option<&Response>) {
    let system = window.global::<System<'_>>();
    let lines: Vec<SharedString> = found.map_or_default(|one| one.lines.iter().map(SharedString::from).collect());
    sync(&system.get_extra_lines(), lines, PartialEq::eq, |model| system.set_extra_lines(model));
    let actions: Vec<ExtraAction> = found.map_or_default(|one| {
        one.actions
            .iter()
            .map(|one| ExtraAction {
                id: one.id.as_str().into(),
                title: one.title.as_str().into(),
                checked: one.checked,
            })
            .collect()
    });
    sync(&system.get_extra_actions(), actions, PartialEq::eq, |model| system.set_extra_actions(model));
}

/// 每個 tick 收背景的結果
pub fn apply(gui: &Gui) {
    // 常駐的 plugin 主動推來的更新：先取下來，等回答都處理完再套用，才排在它們後面
    let pushed = gui.addons.pool.updates();
    while let Ok(done) = gui.addons.results.1.try_recv() {
        match done {
            Done::Answer(name, method, answer) => {
                gui.addons.busy.borrow_mut().remove(&(name.clone(), method));
                answered(gui, name, method, *answer);
            }
            Done::Tab(asked, answer) => tab::answered(gui, &asked, *answer),
            Done::Changed(outcome) => {
                gui.addons.working.set(false);
                gui.addons.asked.borrow_mut().clear();
                settings::market_changed(gui, outcome);
            }
            Done::Scanned(found) => {
                gui.addons.working.set(false);
                if found.done.is_some() {
                    gui.addons.asked.borrow_mut().clear();
                }
                settings::scanned(gui, *found);
            }
        }
    }
    for (name, method, found) in pushed {
        answered(gui, name, method, Ok(found));
    }
}

/// 狀態列與卡片上的字最多幾個
const SHOWN_CHARS: usize = 40;

fn shortened(text: &str) -> String {
    text.chars().take(SHOWN_CHARS).collect()
}

fn answered(gui: &Gui, name: String, method: Method, answer: Result<Response, String>) {
    // 背景查詢失敗只記著（plugin 的頁面看得到）；使用者自己按的動作才寫到訊息列
    if method != Method::Action {
        match &answer {
            Ok(_) => gui.addons.errors.borrow_mut().remove(&name),
            Err(problem) => gui.addons.errors.borrow_mut().insert(name.clone(), problem.clone()),
        };
    }
    match (method, answer) {
        (Method::Filter, Ok(found)) => filter::answered(gui, &name, &found),
        (Method::Card, Ok(found)) => {
            let mut chips: BTreeMap<String, Vec<ChipText>> = BTreeMap::new();
            for one in found.chips {
                let text = ChipText { text: shortened(&one.text), tone: one.tone };
                chips.entry(one.path).or_default().push(text);
            }
            let changed = gui.addons.chips.borrow().get(&name) != Some(&chips);
            if changed {
                gui.addons.chips.borrow_mut().insert(name, chips);
                gui.refresh();
            }
        }
        (Method::Statusbar, Ok(mut found)) => {
            found.text = shortened(&found.text);
            gui.addons.statuses.borrow_mut().insert(name, found);
            show_statusbar(gui);
        }
        (_, Ok(found)) => {
            if !found.message.is_empty() {
                gui.say(&found.message);
            }
            // 做完動作馬上重問狀態
            gui.addons.asked.borrow_mut().remove(&(name, Method::Statusbar));
            poll(gui);
        }
        (Method::Action, Err(problem)) => gui.say(&problem),
        (_, Err(_)) => {}
    }
}

/// 在背景做市集操作或安裝（要抓網路或建置）；一次一件
pub fn run(gui: &Gui, work: impl FnOnce(&Context) -> Result<String, String> + Send + 'static) -> bool {
    background(gui, move |context| Done::Changed(work(context)))
}

/// 掃描語言，跟市集操作排同一個隊：一次一件
pub fn scan(gui: &Gui, work: impl FnOnce(&Context) -> Scanned + Send + 'static) -> bool {
    background(gui, move |context| Done::Scanned(Box::new(work(context))))
}

fn background(gui: &Gui, work: impl FnOnce(&Context) -> Done + Send + 'static) -> bool {
    if gui.addons.working.replace(true) {
        return false;
    }
    let context = gui.context.borrow().clone();
    let sender = gui.addons.results.0.clone();
    drop(thread::spawn(move || drop(sender.send(work(&context)))));
    true
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    tab::bind(window, gui);
    let system = window.global::<System<'_>>();
    let opening = Rc::clone(gui);
    system.on_open_extra(move |name| {
        opening.addons.opened.replace(name.to_string());
        if let Some(shown) = opening.window.upgrade() {
            show_popup(&shown, opening.addons.statuses.borrow().get(name.as_str()));
        }
    });
    let acting = Rc::clone(gui);
    system.on_extra_action(move |action| {
        let name = acting.addons.opened.borrow().clone();
        act(&acting, &name, action.as_str());
    });
}
