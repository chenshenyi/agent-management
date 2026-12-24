//! 視窗：定時重讀 session 狀態，事件呼叫 `actions/`；掃描資料夾在背景執行緒。

/// 綁一個畫面事件：`target` 是 `Rc<Gui>`，`shown` 是還開著的視窗（關掉了就不做）
macro_rules! on {
    ($gui:expr, $owner:expr, $event:ident, |$target:ident, $shown:ident $(, $argument:ident)*| $body:expr) => {{
        let $target = std::rc::Rc::clone($gui);
        $owner.$event(move |$($argument),*| {
            if let Some($shown) = $target.window.upgrade() {
                $body;
            }
        });
    }};
}

mod addons;
mod chrome;
mod dialogs;
mod drop;
#[cfg(test)]
mod flow_tests;
mod highlight;
mod inspector;
#[cfg(test)]
mod layout_tests;
mod locale;
mod main;
mod native;
mod restart;
mod settings;
mod theme;
mod tick;
mod ui;
mod web;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::mem;
use std::path::PathBuf;
use std::rc::{Rc, Weak as RcWeak};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, PlatformError, SharedString, Timer, Weak};

use crate::actions::filter::Search;
use crate::actions::{Context, plugins, worktree};
use crate::model::panel::{Display, Panel};
use crate::model::workspace::tree::{Line, Snapshot};
use am_core::locale::tr;
use am_core::lock::Held;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use main::cards::{self, Chips};
use main::conversation::{quote, reply, tasks, turns};
use main::monitors::tracking::Tracking;
use main::monitors::{approval, attention, usage};
use main::{completion, events, external, view};
use main::{features, filters};
use ui::{AppWindow, Attach, Completion, Detail, Dialogs, Inspector, Place};

/// 選取之後多久再做資料夾頁與右側欄
const AFTER_SELECT: Duration = Duration::from_millis(30);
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
    /// 使用者按了「結束終端機，在這裡接手」，狀態還沒更新：更新後把游標放進輸入框
    taking_over: Cell<bool>,
    /// 最近一次在這個視窗按鍵的時間
    typed: Cell<Option<Instant>>,
    /// 選取換了、還沒做完後續（資料夾頁、右側欄）
    pending_selection: Cell<bool>,
    /// 要附在下一個任務後面的檔案與圖片（session 頁與開啟 session 對話框共用）
    attachments: RefCell<Vec<PathBuf>>,
    /// 要接在下一則訊息後面的引用（只有 session 頁），畫成標籤
    quotes: RefCell<Vec<String>>,
    /// 自己的弱參照，給延後的工作用
    me: RcWeak<Self>,
    /// 側欄卡片上跟上游的差距
    tracking: Arc<Tracking>,
    usage: Arc<usage::Monitor>,
    approvals: Arc<approval::Monitor>,
    attention: attention::State,
    completion: completion::State,
    jump: dialogs::jump::State,
    /// 設定頁正在改哪個資料夾的設定；`None` 是全域
    settings_target: RefCell<Option<PathBuf>>,
    /// 外部 plugin
    addons: addons::State,
    /// 語言掃描的結果
    scan: settings::scan::State,
    claude: settings::claude::State,
    reply: reply::State,
    turns: Arc<turns::Conversations>,
    /// 背景任務的輸出讀到哪裡
    activities: Arc<tasks::Activities>,
    /// 側欄選了哪些篩選（`actions::filter` 的代號）
    filters: RefCell<BTreeSet<String>>,
    /// 側欄連續幾次重算都沒變、沒有 session 在跑：每次多等一秒（最多 3 秒），閒置時不一直重排
    quiet: Cell<u32>,
    last_lines: RefCell<Vec<Line>>,
    /// 目前填進畫面的主題
    theme: theme::Applied,
    languages: highlight::Cache,
    panel: Panel,
    /// 持有期間命令列知道視窗開著
    _window_lock: Option<Held>,
    seen: Cell<external::Stamps>,
    /// 目前畫面上的語系
    locale: locale::Applied,
    web: web::State,
    /// 關掉之後要再開一次
    restart: Cell<bool>,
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
        self.quotes.borrow_mut().clear();
        self.show_attachments();
        quote::show(self);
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
        let text = self.window.upgrade().map_or_default(|window| window.get_filter().to_string());
        // 設定頁開著時側欄只列資料夾與 repo，選的是要改設定的那一個
        let settings = self.settings_open();
        let selected = if settings {
            let target = self.settings_target.borrow();
            target.as_ref().map_or_default(|one| format!("{}{}", events::DIRECTORY_PREFIX, one.display()))
        } else {
            self.selected.borrow().clone()
        };
        // 設定頁開著時側欄只列資料夾，不套用篩選
        let only = if settings { BTreeSet::new() } else { self.filters.borrow().clone() };
        let search = Search { text, only, found: self.addons.filter.found() };
        let sender = self.frames.0.clone();
        let (turns, activities) = (Arc::clone(&self.turns), Arc::clone(&self.activities));
        let watching = self.window.upgrade().is_some_and(|window| attention::watching(&window));
        drop(thread::spawn(move || {
            let selected = view::Selection { key: selected, watching };
            let frame = view::compute(&context, &snapshot, &collapsed, &search, selected, (&turns, &activities));
            drop(sender.send(frame.map(|one| if settings { one.folders_only() } else { one })));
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
            Ok(mut frame) if !self.stale.replace(false) => {
                let unchanged = *self.last_lines.borrow() == frame.lines;
                let busy = frame.lines.iter().any(|line| line.running > 0 || line.attention > 0);
                self.quiet.set(if unchanged && !busy { self.quiet.get().saturating_add(1) } else { 0 });
                if !unchanged {
                    self.last_lines.replace(frame.lines.clone());
                }
                if let Some(window) = self.window.upgrade() {
                    let inspector = window.global::<Inspector<'_>>();
                    let display = Display {
                        branch: inspector.get_show_branch(),
                        agent: inspector.get_show_agent(),
                        mr: inspector.get_show_mr() && plugins::HOSTS.iter().any(|one| self.enabled(one)),
                    };
                    let tracked = self.enabled("tracking");
                    if display.branch && tracked {
                        self.tracking.want(cards::tracking_targets(&frame));
                    }
                    attention::update(self, &window, mem::take(&mut frame.waiting));
                    let tracking = tracked.then_some(&*self.tracking);
                    self.addons.set_targets(cards::external_targets(&frame));
                    self.addons.filter.set_targets(frame.all_targets.clone());
                    filters::fill(self);
                    let mut extra = self.addons.chips();
                    if self.enabled("approval") {
                        self.approvals.add_chips(&cards::places(&frame), &mut extra);
                    }
                    let quiet = mem::take(&mut frame.quiet);
                    let background = mem::take(&mut frame.background);
                    let chips = Chips { display, tracking, extra: &extra, quiet: &quiet, background: &background };
                    let languages = self.languages.current(&self.context.borrow(), &window);
                    view::apply(&window, frame, &chips, &self.reply, &languages);
                }
            }
            Ok(_) => self.refresh(),
            Err(problem) => self.say(&problem.to_string()),
        }
    }

    /// 資料多到讀一次要很久時拉長間隔，不讓背景一直忙
    fn due(&self) -> bool {
        let quiet = Duration::from_secs(u64::from(self.quiet.get().min(2)));
        self.started
            .get()
            .is_none_or(|started| started.elapsed() >= self.spent.get().saturating_mul(IDLE_FACTOR).max(quiet))
    }

    /// 中間欄是不是設定頁
    fn settings_open(&self) -> bool {
        self.window.upgrade().is_some_and(|window| window.get_page() == 1)
    }

    fn enabled(&self, plugin: &str) -> bool {
        self.context.borrow().enabled(plugin)
    }

    fn fill_form(&self) {
        features::apply(self);
        if locale::refresh(self) {
            self.relabel();
        }
        if theme::refresh(self) {
            // 檔案畫面與對話的語法顏色跟著換；對話不等下一次定時重讀
            inspector::render_view(self);
            self.refresh();
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        match view::place(&window, self) {
            Ok(parents) => drop(self.parents.replace(parents)),
            Err(problem) => window.set_message(problem.to_string().into()),
        }
    }

    /// 語系換了：`@tr` 的字自己會換，這裡重填程式放上去的字
    fn relabel(&self) {
        addons::relabel(self);
        settings::relabel(self);
        inspector::relabel(self);
        usage::refresh(&self.usage, self.context.borrow().clone());
        self.refresh();
    }

    /// 選一列：先立刻上底色、清掉中間區，其餘（資料夾頁、右側欄）排到下一次 `tick` 再做，
    /// 側欄的反應不必等它們
    fn select(&self, key: &str) {
        key.clone_into(&mut self.selected.borrow_mut());
        if let Some(window) = self.window.upgrade() {
            window.set_message(SharedString::new());
            if !self.attachments.borrow().is_empty() || !self.quotes.borrow().is_empty() {
                self.clear_attachments();
            }
            cards::highlight(&window, key);
            window.set_place(Place::default());
            window.set_detail(Detail::default());
            dialogs::conversation::switched(&window);
            window.global::<Completion<'_>>().invoke_close();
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
                gui.finish_selection(false);
            }
        });
    }

    /// 後面馬上要用到右側欄的資料夾（開 diff、右鍵動作）時用：選完立刻把後續做完
    fn select_now(&self, key: &str) {
        self.select(key);
        self.pending_selection.set(false);
        self.finish_selection(true);
    }

    /// `select` 留到後面做的事；`now` 是要等右側欄的資料夾看完
    fn finish_selection(&self, now: bool) {
        self.fill_form();
        inspector::follow_selection(self, now);
        dialogs::worktree::show_setup(self);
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
            self.say(tr("The previous action is still running; wait for it to finish"));
            return false;
        }
        self.set_busy(label);
        self.background(work, |gui, outcome| {
            // 先放開再接著做：`then` 可能馬上再開始下一件
            gui.set_busy("");
            then(gui, outcome);
        });
        true
    }

    /// 跟 `spawn` 一樣，但不佔「一次只做一件」的位置：只是讀或問，期間還能做別的
    fn background<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Context) -> T + Send + 'static,
        then: impl FnOnce(&Self, T) + Send + 'static,
    ) {
        let context = self.context.borrow().clone();
        let sender = self.jobs.0.clone();
        drop(thread::spawn(move || {
            let outcome = work(&context);
            // 接收端關閉代表視窗已經關了
            drop(sender.send(Box::new(move |gui: &Self| then(gui, outcome))));
        }));
    }
}

fn open() -> Result<AppWindow, PlatformError> {
    chrome::select_backend()?;
    let window = AppWindow::new()?;
    locale::install()?;
    chrome::bind(&window);
    chrome::align(&window);
    Ok(window)
}

fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    main::bind(window, gui);
    addons::bind(window, gui);
    dialogs::bind(window, gui);
    settings::bind(window, gui);
    inspector::bind(window, gui);
    web::bind(window, gui);
}

pub fn run(context: Context, problem: Option<Problem>) -> Outcome {
    let failed = |error: PlatformError| Problem::Fatal(trf!("Could not open the window: {error}", error));
    let window = open().map_err(failed)?;
    plugins::hold(&context);
    let gui = build(context, &window)?;
    start(&window, &gui, problem);
    let _ticking = tick::start(&gui);
    window.run().map_err(failed)?;
    finish(&gui, &window)
}

fn build(context: Context, window: &AppWindow) -> Outcome<Rc<Gui>> {
    let panel = Panel::new(&context.local.state());
    let window_lock = panel.claim()?;
    let addons = addons::State::new(&context);
    Ok(Rc::new_cyclic(|me| Gui {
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
        taking_over: Cell::default(),
        typed: Cell::default(),
        pending_selection: Cell::default(),
        attachments: RefCell::default(),
        quotes: RefCell::default(),
        me: RcWeak::clone(me),
        tracking: Arc::default(),
        usage: Arc::default(),
        approvals: Arc::default(),
        attention: attention::State::default(),
        completion: completion::State::default(),
        jump: dialogs::jump::State::default(),
        settings_target: RefCell::default(),
        addons,
        scan: settings::scan::State::default(),
        claude: settings::claude::State::default(),
        reply: reply::State::default(),
        turns: Arc::default(),
        activities: Arc::default(),
        filters: RefCell::default(),
        quiet: Cell::default(),
        last_lines: RefCell::default(),
        theme: theme::Applied::default(),
        languages: highlight::Cache::default(),
        panel,
        _window_lock: window_lock,
        seen: Cell::default(),
        locale: locale::Applied::default(),
        web: web::State::default(),
        restart: Cell::default(),
    }))
}

fn start(window: &AppWindow, gui: &Rc<Gui>, problem: Option<Problem>) {
    bind(window, gui);
    gui.seen.set(external::stamps(gui));
    gui.refresh();
    if let Some(problem) = problem {
        gui.say(&trf!("{problem}\nUsing the default settings for now.", problem));
    }
    gui.rescan();
}

/// 視窗關了：存設定頁打到一半的欄位；是按「重新啟動」關的就再開
fn finish(gui: &Gui, window: &AppWindow) -> Outcome {
    settings::flush(gui, window);
    if gui.restart.get() { restart::spawn() } else { Ok(()) }
}
