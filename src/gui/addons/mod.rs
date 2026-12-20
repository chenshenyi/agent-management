//! 視窗裡的外部 plugin：照各自的間隔在背景問它們，把回答放上狀態列與側欄卡片；加市集、安裝也在背景做。

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Debug, Formatter};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, SharedString};

use super::Gui;
use super::main::view::list;
use super::settings;
use super::ui::{AppWindow, Extra, ExtraAction, System};
use crate::actions::Context;
use crate::actions::market::{self, Installed, Preview};
use crate::model::plugins::external::{Extension, MIN_INTERVAL, Response, Target};

/// 沒寫間隔的 plugin 幾秒問一次
const INTERVAL: u64 = 30;

enum Done {
    /// plugin 的回答；`method` 是 `statusbar`、`card` 或 `action`
    Answer(String, &'static str, Result<Response, String>),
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
    /// 側欄上的 repo 與 worktree
    targets: RefCell<Vec<Target>>,
    /// 彈出視窗目前是哪個 plugin 的
    opened: RefCell<String>,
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
            chips: RefCell::default(),
            targets: RefCell::default(),
            opened: RefCell::default(),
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
    let sender = gui.addons.results.0.clone();
    drop(thread::spawn(move || {
        let answer = market::ask(&context, &plugin, method, action.as_deref(), &targets);
        // 接收端關閉代表視窗已經關了
        drop(sender.send(Done::Answer(name, method, answer)));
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

/// 約每秒一次：該問的 plugin 問一下，停用或解除安裝的拿掉
pub fn poll(gui: &Gui) {
    let context = gui.context.borrow().clone();
    let status = market::active(&context, Extension::Statusbar);
    let cards = market::active(&context, Extension::Card);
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
                answered(gui, name, method, answer);
            }
            Done::Changed(outcome) => {
                gui.addons.working.set(false);
                gui.addons.asked.borrow_mut().clear();
                settings::market_changed(gui, outcome);
            }
        }
    }
}

fn answered(gui: &Gui, name: String, method: &'static str, answer: Result<Response, String>) {
    match (method, answer) {
        ("card", Ok(found)) => {
            let chips: BTreeMap<String, String> = found.chips.into_iter().map(|one| (one.path, one.text)).collect();
            let changed = gui.addons.chips.borrow().get(&name) != Some(&chips);
            if changed {
                gui.addons.chips.borrow_mut().insert(name, chips);
                gui.refresh();
            }
        }
        ("statusbar", Ok(found)) => {
            gui.addons.statuses.borrow_mut().insert(name, found);
            show_statusbar(gui);
        }
        (_, Ok(found)) => {
            gui.say(&found.message);
            // 做完動作馬上重問狀態
            gui.addons.asked.borrow_mut().remove(&(name, "statusbar"));
            poll(gui);
        }
        (_, Err(problem)) => gui.say(&problem),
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
