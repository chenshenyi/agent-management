//! 視窗：定時重讀 session 狀態，事件呼叫 `actions/`；掃描資料夾在背景執行緒。

mod dialogs;
mod events;
mod settings;
mod ui;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use slint::{ComponentHandle as _, PlatformError, SharedString, Timer, TimerMode, Weak};

use crate::actions::{Context, worktree};
use crate::model::panel::{Command, Panel};
use crate::model::workspace::tree::Snapshot;
use crate::system::config::Config;
use crate::system::problem::{Outcome, Problem};
use ui::{AppWindow, Dialogs};

const TICK: Duration = Duration::from_millis(200);
/// 每幾個 tick 重讀一次 session 狀態
const TICKS_PER_UPDATE: u32 = 5;
/// 兩次更新至少隔「上次花的時間」的幾倍
const IDLE_FACTOR: u32 = 4;

/// 背景工作做完後，回到 UI 執行緒要做的事
type Finished = Box<dyn FnOnce(&Gui) + Send>;

struct Gui {
    /// 存了設定之後換掉
    context: RefCell<Context>,
    window: Weak<AppWindow>,
    /// 選到的列（`tree::Item::key`）
    selected: RefCell<String>,
    collapsed: RefCell<BTreeSet<String>>,
    snapshot: RefCell<Arc<Snapshot>>,
    /// 「掛在」下拉選單各項代表的父節點
    parents: RefCell<Vec<Option<PathBuf>>>,
    dialog: RefCell<dialogs::State>,
    scanned: (Sender<Outcome<Snapshot>>, Receiver<Outcome<Snapshot>>),
    ticks: Cell<u32>,
    jobs: (Sender<Finished>, Receiver<Finished>),
    frames: (Sender<Outcome<view::Frame>>, Receiver<Outcome<view::Frame>>),
    refreshing: Cell<bool>,
    /// 算的期間又有變動，算完要再算一次
    stale: Cell<bool>,
    /// 上次開始算的時間與花了多久
    started: Cell<Option<Instant>>,
    spent: Cell<Duration>,
    working: Cell<bool>,
    panel: Panel,
    /// 持有期間命令列知道視窗開著
    _window_lock: Option<File>,
    /// workspace.json、config.toml 上次看到的修改時間
    seen: Cell<(Option<SystemTime>, Option<SystemTime>)>,
}

impl Gui {
    fn say(&self, message: &str) {
        if let Some(window) = self.window.upgrade() {
            window.set_message(message.into());
        }
    }

    /// 在背景重讀狀態，好了由 `tick` 放上視窗
    fn refresh(&self) {
        if self.refreshing.replace(true) {
            self.stale.set(true);
            return;
        }
        self.started.set(Some(Instant::now()));
        let context = self.context.borrow().clone();
        let snapshot = Arc::clone(&self.snapshot.borrow());
        let collapsed = self.collapsed.borrow().clone();
        let selected = self.selected.borrow().clone();
        let sender = self.frames.0.clone();
        drop(thread::spawn(move || drop(sender.send(view::compute(&context, &snapshot, &collapsed, selected)))));
    }

    fn show_frame(&self) {
        let Ok(outcome) = self.frames.1.try_recv() else {
            return;
        };
        self.refreshing.set(false);
        self.spent.set(self.started.get().map_or(Duration::ZERO, |started| started.elapsed()));
        // 算的期間選到別的就丟掉，重算
        match outcome {
            Ok(frame) if !self.stale.replace(false) => {
                if let Some(window) = self.window.upgrade() {
                    view::apply(&window, frame);
                }
            }
            Ok(_) => self.refresh(),
            Err(problem) => self.say(&problem.to_string()),
        }
    }

    /// 資料多到讀一次要很久時拉長間隔，不讓背景一直忙
    fn due(&self) -> bool {
        self.started.get().is_none_or(|started| started.elapsed() >= self.spent.get().saturating_mul(IDLE_FACTOR))
    }

    fn fill_form(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        match view::place(&window, self) {
            Ok(parents) => drop(self.parents.replace(parents)),
            Err(problem) => window.set_message(problem.to_string().into()),
        }
    }

    fn select(&self, key: &str) {
        key.clone_into(&mut self.selected.borrow_mut());
        if let Some(window) = self.window.upgrade() {
            window.set_message(SharedString::new());
            window.invoke_selection_changed();
        }
        self.fill_form();
        self.refresh();
    }

    fn rescan(&self) {
        if let Some(window) = self.window.upgrade() {
            window.set_scanning(true);
        }
        let context = self.context.borrow().clone();
        let sender = self.scanned.0.clone();
        // 接收端關閉代表視窗已經關了
        drop(thread::spawn(move || drop(sender.send(worktree::snapshot(&context)))));
    }

    fn set_busy(&self, label: &str) {
        self.working.set(!label.is_empty());
        if let Some(window) = self.window.upgrade() {
            window.set_busy(label.into());
            window.global::<Dialogs<'_>>().set_busy(!label.is_empty());
        }
    }

    /// 在背景執行緒做 `work`，做完回 UI 執行緒呼叫 `then`。一次只做一件，忙的時候回傳 `false`
    fn spawn<T: Send + 'static>(
        &self,
        label: &str,
        work: impl FnOnce(&Context) -> T + Send + 'static,
        then: impl FnOnce(&Self, T) + Send + 'static,
    ) -> bool {
        if self.working.get() {
            self.say("上一個動作還在進行，等它做完");
            return false;
        }
        self.set_busy(label);
        let context = self.context.borrow().clone();
        let sender = self.jobs.0.clone();
        drop(thread::spawn(move || {
            let outcome = work(&context);
            // 接收端關閉代表視窗已經關了
            drop(sender.send(Box::new(move |gui: &Self| then(gui, outcome))));
        }));
        true
    }

    fn stamps(&self) -> (Option<SystemTime>, Option<SystemTime>) {
        let context = self.context.borrow();
        let modified = |path: PathBuf| fs::metadata(path).and_then(|metadata| metadata.modified()).ok();
        (modified(context.local.workspace_file()), modified(context.local.config_file()))
    }

    /// 命令列（或手動）改了工作區或設定檔就跟上
    fn follow_files(&self) {
        let now = self.stamps();
        let before = self.seen.replace(now);
        if now.0 != before.0 {
            self.rescan();
        }
        if now.1 != before.1 {
            let loaded = Config::load(&self.context.borrow().local.config_file());
            match loaded {
                Ok(config) => {
                    self.context.borrow_mut().config = config;
                    self.fill_form();
                    if let Some(window) = self.window.upgrade() {
                        settings::follow(self, &window);
                    }
                }
                Err(problem) => self.say(&problem.to_string()),
            }
        }
    }

    fn run_panel_commands(&self) {
        let commands = match self.panel.take() {
            Ok(commands) => commands,
            Err(problem) => return self.say(&problem.to_string()),
        };
        for command in commands {
            match command {
                Command::Select { target } if Path::new(&target).is_absolute() => {
                    self.show_main();
                    self.select(&format!("{}{target}", events::DIRECTORY_PREFIX));
                }
                Command::Select { target } => {
                    self.show_main();
                    self.select(&format!("session:{target}"));
                }
                Command::Toggle { target } => {
                    events::toggle(self, &format!("{}{}", events::DIRECTORY_PREFIX, target.display()));
                }
                Command::Settings { repository } => settings::show(self, repository.as_deref()),
                Command::Rescan => self.rescan(),
            }
        }
    }

    fn show_main(&self) {
        if let Some(window) = self.window.upgrade() {
            window.set_page(0);
        }
    }

    fn tick(&self) {
        self.run_panel_commands();
        self.show_frame();
        while let Ok(finished) = self.jobs.1.try_recv() {
            self.set_busy("");
            finished(self);
        }
        if let Ok(outcome) = self.scanned.1.try_recv() {
            if let Some(window) = self.window.upgrade() {
                window.set_scanning(false);
            }
            match outcome {
                Ok(snapshot) => {
                    if !snapshot.errors.is_empty() {
                        self.say(&snapshot.errors.join("\n"));
                    }
                    self.snapshot.replace(Arc::new(snapshot));
                    self.fill_form();
                    self.refresh();
                }
                Err(problem) => self.say(&problem.to_string()),
            }
        }
        self.ticks.set(self.ticks.get().wrapping_add(1));
        if self.ticks.get().is_multiple_of(TICKS_PER_UPDATE) {
            self.follow_files();
            if self.due() {
                self.refresh();
            }
        }
    }
}

pub fn run(context: Context, problem: Option<Problem>) -> Outcome {
    let failed = |error: PlatformError| Problem::Fatal(format!("無法開視窗：{error}"));
    let window = AppWindow::new().map_err(failed)?;
    let panel = Panel::new(&context.local.state());
    let window_lock = panel.claim()?;
    let gui = Rc::new(Gui {
        context: RefCell::new(context),
        window: window.as_weak(),
        selected: RefCell::default(),
        collapsed: RefCell::default(),
        snapshot: RefCell::default(),
        parents: RefCell::default(),
        dialog: RefCell::default(),
        scanned: mpsc::channel(),
        ticks: Cell::default(),
        jobs: mpsc::channel(),
        frames: mpsc::channel(),
        refreshing: Cell::default(),
        stale: Cell::default(),
        started: Cell::default(),
        spent: Cell::default(),
        working: Cell::default(),
        panel,
        _window_lock: window_lock,
        seen: Cell::default(),
    });
    events::bind(&window, &gui);
    dialogs::bind(&window, &gui);
    settings::bind(&window, &gui);
    gui.seen.set(gui.stamps());
    gui.refresh();
    if let Some(problem) = problem {
        gui.say(&format!("{problem}\n先用預設設定。"));
    }
    gui.rescan();

    let timer = Timer::default();
    let ticking = Rc::clone(&gui);
    timer.start(TimerMode::Repeated, TICK, move || ticking.tick());
    window.run().map_err(failed)
}
