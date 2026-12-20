//! 視窗：定時重讀 session 狀態，事件呼叫 `actions/`；掃描資料夾在背景執行緒。

mod addons;
mod chrome;
mod dialogs;
mod drop;
mod inspector;
mod main;
mod native;
mod settings;
mod ui;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs::File;
use std::path::PathBuf;
use std::rc::{Rc, Weak as RcWeak};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use slint::{ComponentHandle as _, PlatformError, SharedString, Timer, TimerMode, Weak};

use crate::actions::{Context, worktree};
use crate::model::panel::{Display, Panel};
use crate::model::workspace::tree::Snapshot;
use crate::system::problem::{Outcome, Problem};
use main::cards::{self, Chips};
use main::features;
use main::forge::Forge;
use main::tracking::Tracking;
use main::{completion, events, external, quote, system, usage, view};
use ui::{AppWindow, Attach, Completion, Detail, Dialogs, Inspector, Place};

/// 選取之後多久再做資料夾頁與右側欄
const AFTER_SELECT: Duration = Duration::from_millis(30);
const TICK: Duration = Duration::from_millis(200);
/// 每幾個 tick 重讀一次 session 狀態
const TICKS_PER_UPDATE: u32 = 5;
/// 兩次更新至少隔「上次花的時間」的幾倍
const IDLE_FACTOR: u32 = 4;
/// 每幾個 tick 更新一次用量
const TICKS_PER_USAGE: u32 = 150;
/// 每幾個 tick 讀一次系統效能
const TICKS_PER_SAMPLE: u32 = 10;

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
    inspector: RefCell<inspector::State>,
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
    /// 選取換了、還沒做完後續（資料夾頁、右側欄）
    pending_selection: Cell<bool>,
    /// 要附在下一個任務後面的檔案與圖片（session 頁與開啟 session 對話框共用）
    attachments: RefCell<Vec<PathBuf>>,
    /// 自己的弱參照，給延後的工作用
    me: RcWeak<Self>,
    /// 側欄卡片上的 MR（背景查，記在記憶體）
    forge: Arc<Forge>,
    /// 側欄卡片上跟上游的差距
    tracking: Arc<Tracking>,
    usage: Arc<usage::Monitor>,
    system: system::Monitor,
    completion: completion::State,
    /// 外部 plugin
    addons: addons::State,
    panel: Panel,
    /// 持有期間命令列知道視窗開著
    _window_lock: Option<File>,
    /// workspace.json、config.toml 上次看到的修改時間
    seen: Cell<(Option<SystemTime>, Option<SystemTime>)>,
}

impl Gui {
    /// 把附件清單放上畫面
    fn show_attachments(&self) {
        if let Some(window) = self.window.upgrade() {
            let names: Vec<SharedString> = self
                .attachments
                .borrow()
                .iter()
                .map(|file| {
                    file.file_name()
                        .map_or_else(|| file.to_string_lossy(), |name| name.to_string_lossy())
                        .as_ref()
                        .into()
                })
                .collect();
            window.global::<Attach<'_>>().set_names(view::list(names));
        }
    }

    fn clear_attachments(&self) {
        self.attachments.borrow_mut().clear();
        self.show_attachments();
    }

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
        let filter = self.window.upgrade().map_or_default(|window| window.get_filter());
        let selected = self.selected.borrow().clone();
        let sender = self.frames.0.clone();
        drop(thread::spawn(move || {
            drop(sender.send(view::compute(&context, &snapshot, &collapsed, filter.as_str(), selected)));
        }));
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
                    let inspector = window.global::<Inspector<'_>>();
                    let display = Display {
                        branch: inspector.get_show_branch(),
                        agent: inspector.get_show_agent(),
                        mr: inspector.get_show_mr() && self.enabled("mr"),
                    };
                    let tracked = self.enabled("tracking");
                    if display.mr {
                        self.forge.want(cards::merge_request_targets(&frame));
                    }
                    if display.branch && tracked {
                        self.tracking.want(cards::tracking_targets(&frame));
                    }
                    let tracking = tracked.then_some(&*self.tracking);
                    self.addons.set_targets(cards::external_targets(&frame));
                    let extra = self.addons.chips();
                    view::apply(&window, frame, &Chips { display, forge: &self.forge, tracking, extra: &extra });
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

    fn enabled(&self, plugin: &str) -> bool {
        self.context.borrow().config.enabled(plugin)
    }

    fn fill_form(&self) {
        features::apply(self);
        let Some(window) = self.window.upgrade() else {
            return;
        };
        match view::place(&window, self) {
            Ok(parents) => drop(self.parents.replace(parents)),
            Err(problem) => window.set_message(problem.to_string().into()),
        }
    }

    /// 選一列：先立刻上底色、清掉中間區，其餘（資料夾頁、右側欄）排到下一次 `tick` 再做，
    /// 側欄的反應不必等它們
    fn select(&self, key: &str) {
        key.clone_into(&mut self.selected.borrow_mut());
        if let Some(window) = self.window.upgrade() {
            window.set_message(SharedString::new());
            if !self.attachments.borrow().is_empty() {
                self.clear_attachments();
            }
            cards::highlight(&window, key);
            window.set_place(Place::default());
            window.set_detail(Detail::default());
            window.global::<Completion<'_>>().invoke_close();
            window.invoke_selection_changed();
        }
        // 算到一半的舊畫面不能把舊的選取蓋回來
        self.refresh();
        self.pending_selection.set(true);
        // 讓畫面先畫出新的選取，再做後續
        let me = RcWeak::clone(&self.me);
        Timer::single_shot(AFTER_SELECT, move || {
            if let Some(gui) = me.upgrade()
                && gui.pending_selection.replace(false)
            {
                gui.finish_selection();
            }
        });
    }

    /// 後面馬上要用到右側欄的資料夾（開 diff、右鍵動作）時用：選完立刻把後續做完
    fn select_now(&self, key: &str) {
        self.select(key);
        self.pending_selection.set(false);
        self.finish_selection();
    }

    /// `select` 留到後面做的事
    fn finish_selection(&self) {
        self.fill_form();
        inspector::follow_selection(self);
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
            if label.is_empty() {
                window.set_sending(SharedString::new());
            }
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

    fn tick(&self) {
        external::run_panel_commands(self);
        self.show_frame();
        if self.pending_selection.replace(false) {
            self.finish_selection();
        }
        // 背景查到新的 MR 或跟上游的差距：重畫側欄
        if self.forge.take_changed() | self.tracking.take_changed() {
            self.refresh();
        }
        inspector::tick(self);
        usage::apply(self);
        system::apply(self);
        completion::apply_results(self);
        addons::apply(self);
        if self.ticks.get().is_multiple_of(TICKS_PER_UPDATE) {
            addons::poll(self);
        }
        if self.ticks.get().is_multiple_of(TICKS_PER_SAMPLE) && self.enabled("system") {
            system::sample(&self.system);
        }
        if self.ticks.get().is_multiple_of(TICKS_PER_USAGE) && self.enabled("usage") {
            usage::refresh(&self.usage, self.context.borrow().clone());
        }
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
            external::follow_files(self);
            if self.due() {
                self.refresh();
            }
        }
    }
}

pub fn run(context: Context, problem: Option<Problem>) -> Outcome {
    let failed = |error: PlatformError| Problem::Fatal(format!("無法開視窗：{error}"));
    chrome::select_backend().map_err(failed)?;
    let window = AppWindow::new().map_err(failed)?;
    chrome::bind(&window);
    chrome::align(&window);
    let panel = Panel::new(&context.local.state());
    let window_lock = panel.claim()?;
    let gui = Rc::new_cyclic(|me| Gui {
        context: RefCell::new(context),
        window: window.as_weak(),
        selected: RefCell::default(),
        collapsed: RefCell::default(),
        snapshot: RefCell::default(),
        parents: RefCell::default(),
        dialog: RefCell::default(),
        inspector: RefCell::default(),
        scanned: mpsc::channel(),
        ticks: Cell::default(),
        jobs: mpsc::channel(),
        frames: mpsc::channel(),
        refreshing: Cell::default(),
        stale: Cell::default(),
        started: Cell::default(),
        spent: Cell::default(),
        working: Cell::default(),
        pending_selection: Cell::default(),
        attachments: RefCell::default(),
        me: RcWeak::clone(me),
        forge: Arc::default(),
        tracking: Arc::default(),
        usage: Arc::default(),
        system: system::Monitor::default(),
        completion: completion::State::default(),
        addons: addons::State::default(),
        panel,
        _window_lock: window_lock,
        seen: Cell::default(),
    });
    events::bind(&window, &gui);
    native::bind(&window, &gui);
    usage::bind(&window, &gui);
    system::bind(&window, &gui);
    completion::bind(&window, &gui);
    addons::bind(&window, &gui);
    quote::bind(&window, &gui);
    dialogs::bind(&window, &gui);
    settings::bind(&window, &gui);
    inspector::bind(&window, &gui);
    gui.seen.set(external::stamps(&gui));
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
