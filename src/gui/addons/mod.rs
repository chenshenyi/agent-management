//! 視窗裡的外部 plugin：照各自的間隔在背景問它們，把回答放上狀態列與側欄卡片；加市集、安裝也在背景做。

pub mod tab;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Debug, Formatter};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use slint::{ComponentHandle as _, SharedString};

use super::Gui;
use super::main::view::list;
use super::settings;
use super::ui::{AppWindow, Extra, ExtraAction, System};
use crate::actions::Context;
use crate::actions::plugins::{self as market, Installed, Preview, Query};
use crate::model::plugins::external::{Extension, MIN_INTERVAL, Response, Target};

/// 沒寫間隔的 plugin 幾秒問一次
const INTERVAL: u64 = 30;

enum Done {
    /// plugin 的回答；`method` 是 `statusbar`、`card` 或 `action`
    Answer(String, &'static str, Box<Result<Response, String>>),
    /// 分頁的回答；帶世代編號
    Tab(u64, Box<Result<Response, String>>),
    /// 市集操作或安裝做完：給使用者看的一句話
    Changed(Result<String, String>),
}

#[derive(Debug)]
pub struct State {
    results: (Sender<Done>, Receiver<Done>),
    /// 上次問的時間；問的期間不重問
    asked: RefCell<BTreeMap<(String, &'static str), Instant>>,
    busy: RefCell<BTreeSet<(String, &'static str)>>,
    statuses: RefCell<BTreeMap<String, Response>>,
    chips: RefCell<BTreeMap<String, BTreeMap<String, String>>>,
    /// 裝好的清單，與讀它時 `changed` 記號的修改時間；每秒只看一次修改時間
    installed: RefCell<Option<(Option<SystemTime>, Vec<Installed>)>>,
    /// 背景查詢最後一次的錯誤：plugin → 訊息
    errors: RefCell<BTreeMap<String, String>>,
    /// 側欄上的 repo 與 worktree
    targets: RefCell<Vec<Target>>,
    /// 彈出視窗目前是哪個 plugin 的
    opened: RefCell<String>,
    pub tab: tab::State,
    /// 等使用者確認的安裝
    pub pending: RefCell<Option<Preview>>,
    /// 市集操作或安裝進行中
    pub working: Cell<bool>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            results: mpsc::channel(),
            asked: RefCell::default(),
            busy: RefCell::default(),
            statuses: RefCell::default(),
            installed: RefCell::default(),
            errors: RefCell::default(),
            chips: RefCell::default(),
            targets: RefCell::default(),
            opened: RefCell::default(),
            tab: tab::State::default(),
            pending: RefCell::default(),
            working: Cell::default(),
        }
    }
}

impl Debug for Done {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Done")
    }
}

impl State {
    /// 卡片上要顯示的字：資料夾 → 各 plugin 的字接起來
    pub fn chips(&self) -> BTreeMap<PathBuf, String> {
        let mut joined: BTreeMap<PathBuf, String> = BTreeMap::new();
        for found in self.chips.borrow().values() {
            for (path, text) in found {
                let chip = joined.entry(PathBuf::from(path)).or_default();
                if !chip.is_empty() {
                    chip.push_str("  ");
                }
                chip.push_str(text);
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
fn ask(gui: &Gui, plugin: Installed, method: &'static str, action: Option<String>) {
    let name = plugin.manifest.name.clone();
    let key = (name.clone(), method);
    if !gui.addons.busy.borrow_mut().insert(key.clone()) {
        return;
    }
    gui.addons.asked.borrow_mut().insert(key, Instant::now());
    let context = gui.context.borrow().clone();
    let targets = if method == "card" { gui.addons.targets.borrow().clone() } else { Vec::new() };
    let query = Query { action, targets, ..Query::default() };
    let sender = gui.addons.results.0.clone();
    drop(thread::spawn(move || {
        let answer = market::ask(&context, &plugin, method, &query);
        // 接收端關閉代表視窗已經關了
        drop(sender.send(Done::Answer(name, method, Box::new(answer))));
    }));
}

fn due(gui: &Gui, plugin: &Installed, method: &'static str) -> bool {
    let interval = match plugin.manifest.interval {
        0 => INTERVAL,
        seconds => seconds.max(MIN_INTERVAL),
    };
    let asked = gui.addons.asked.borrow().get(&(plugin.manifest.name.clone(), method)).copied();
    asked.is_none_or(|at| at.elapsed() >= Duration::from_secs(interval))
}

/// 裝好的 plugin；安裝或解除安裝過（視窗或命令列）才重讀
fn installed(gui: &Gui) -> Vec<Installed> {
    let context = gui.context.borrow();
    let stamp = fs::metadata(market::changed_marker(&context)).and_then(|one| one.modified()).ok();
    let mut cached = gui.addons.installed.borrow_mut();
    match cached.as_ref() {
        Some((seen, list)) if *seen == stamp => list.clone(),
        _ => {
            let list = market::installed(&context);
            *cached = Some((stamp, list.clone()));
            list
        }
    }
}

/// 約每秒一次：該問的 plugin 問一下，停用或解除安裝的拿掉
pub fn poll(gui: &Gui) {
    tab::buttons(gui);
    let all = installed(gui);
    let active = |extension: Extension| -> Vec<Installed> {
        let config = &gui.context.borrow().config;
        all.iter()
            .filter(|one| one.manifest.contributes.contains(&extension) && config.enabled(&one.manifest.name))
            .cloned()
            .collect()
    };
    let status = active(Extension::Statusbar);
    let cards = active(Extension::Card);
    let gone = {
        let mut statuses = gui.addons.statuses.borrow_mut();
        let mut chips = gui.addons.chips.borrow_mut();
        let before = (statuses.len(), chips.len());
        statuses.retain(|name, _| status.iter().any(|one| one.manifest.name == *name));
        chips.retain(|name, _| cards.iter().any(|one| one.manifest.name == *name));
        before != (statuses.len(), chips.len())
    };
    if gone {
        show_statusbar(gui);
        gui.refresh();
    }
    for plugin in status {
        if due(gui, &plugin, "statusbar") {
            ask(gui, plugin, "statusbar", None);
        }
    }
    let ready = !gui.addons.targets.borrow().is_empty();
    for plugin in cards {
        if ready && due(gui, &plugin, "card") {
            ask(gui, plugin, "card", None);
        }
    }
}

fn show_statusbar(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let statuses = gui.addons.statuses.borrow();
    let system = window.global::<System<'_>>();
    let extras = statuses.iter().map(|(name, one)| Extra { id: name.as_str().into(), text: one.text.as_str().into() });
    system.set_extras(list(extras.collect()));
    show_popup(&window, statuses.get(gui.addons.opened.borrow().as_str()));
}

fn show_popup(window: &AppWindow, found: Option<&Response>) {
    let system = window.global::<System<'_>>();
    let lines = found.map_or_default(|one| one.lines.iter().map(SharedString::from).collect());
    system.set_extra_lines(list(lines));
    let actions = found.map_or_default(|one| {
        one.actions
            .iter()
            .map(|one| ExtraAction { id: one.id.as_str().into(), title: one.title.as_str().into() })
            .collect()
    });
    system.set_extra_actions(list(actions));
}

/// 每個 tick 收背景的結果
pub fn apply(gui: &Gui) {
    while let Ok(done) = gui.addons.results.1.try_recv() {
        match done {
            Done::Answer(name, method, answer) => {
                gui.addons.busy.borrow_mut().remove(&(name.clone(), method));
                answered(gui, name, method, *answer);
            }
            Done::Tab(generation, answer) => tab::answered(gui, generation, *answer),
            Done::Changed(outcome) => {
                gui.addons.working.set(false);
                gui.addons.asked.borrow_mut().clear();
                settings::market_changed(gui, outcome);
            }
        }
    }
}

/// 狀態列與卡片上的字最多幾個
const SHOWN_CHARS: usize = 40;

fn shortened(text: &str) -> String {
    text.chars().take(SHOWN_CHARS).collect()
}

fn answered(gui: &Gui, name: String, method: &'static str, answer: Result<Response, String>) {
    // 背景查詢失敗只記著（plugin 的頁面看得到）；使用者自己按的動作才寫到訊息列
    if method != "action" {
        match &answer {
            Ok(_) => gui.addons.errors.borrow_mut().remove(&name),
            Err(problem) => gui.addons.errors.borrow_mut().insert(name.clone(), problem.clone()),
        };
    }
    match (method, answer) {
        ("card", Ok(found)) => {
            let chips: BTreeMap<String, String> =
                found.chips.into_iter().map(|one| (one.path, shortened(&one.text))).collect();
            let changed = gui.addons.chips.borrow().get(&name) != Some(&chips);
            if changed {
                gui.addons.chips.borrow_mut().insert(name, chips);
                gui.refresh();
            }
        }
        ("statusbar", Ok(mut found)) => {
            found.text = shortened(&found.text);
            gui.addons.statuses.borrow_mut().insert(name, found);
            show_statusbar(gui);
        }
        (_, Ok(found)) => {
            gui.say(&found.message);
            // 做完動作馬上重問狀態
            gui.addons.asked.borrow_mut().remove(&(name, "statusbar"));
            poll(gui);
        }
        ("action", Err(problem)) => gui.say(&problem),
        (_, Err(_)) => {}
    }
}

/// 在背景做市集操作或安裝（要抓網路或建置）；一次一件
pub fn run(gui: &Gui, work: impl FnOnce(&Context) -> Result<String, String> + Send + 'static) -> bool {
    if gui.addons.working.replace(true) {
        return false;
    }
    let context = gui.context.borrow().clone();
    let sender = gui.addons.results.0.clone();
    drop(thread::spawn(move || drop(sender.send(Done::Changed(work(&context))))));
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
        let found = market::by_name(&acting.context.borrow()).remove(&name);
        if let Some(plugin) = found {
            ask(&acting, plugin, "action", Some(action.to_string()));
        }
    });
}
