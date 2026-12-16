//! 視窗：定時重讀 session 狀態，事件呼叫 `actions/`；掃描資料夾在背景執行緒。

mod dialogs;
mod events;
mod ui;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use slint::{ComponentHandle as _, PlatformError, SharedString, Timer, TimerMode, Weak};

use crate::actions::{Context, worktree};
use crate::model::workspace::tree::Snapshot;
use crate::system::problem::{Outcome, Problem};
use ui::AppWindow;

const TICK: Duration = Duration::from_millis(200);
/// 每幾個 tick 重讀一次 session 狀態
const TICKS_PER_UPDATE: u32 = 5;

struct Gui {
    /// 存了設定之後換掉
    context: RefCell<Context>,
    window: Weak<AppWindow>,
    /// 選到的列（`tree::Item::key`）
    selected: RefCell<String>,
    collapsed: RefCell<BTreeSet<String>>,
    snapshot: RefCell<Snapshot>,
    /// 「掛在」下拉選單各項代表的父節點
    parents: RefCell<Vec<Option<PathBuf>>>,
    dialog: RefCell<dialogs::State>,
    scanned: (Sender<Outcome<Snapshot>>, Receiver<Outcome<Snapshot>>),
    ticks: Cell<u32>,
}

impl Gui {
    fn say(&self, message: &str) {
        if let Some(window) = self.window.upgrade() {
            window.set_message(message.into());
        }
    }

    fn refresh(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if let Err(problem) = view::update(&window, self) {
            window.set_message(problem.to_string().into());
        }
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

    fn tick(&self) {
        if let Ok(outcome) = self.scanned.1.try_recv() {
            if let Some(window) = self.window.upgrade() {
                window.set_scanning(false);
            }
            match outcome {
                Ok(snapshot) => {
                    if !snapshot.errors.is_empty() {
                        self.say(&snapshot.errors.join("\n"));
                    }
                    self.snapshot.replace(snapshot);
                    self.fill_form();
                    self.refresh();
                }
                Err(problem) => self.say(&problem.to_string()),
            }
        }
        self.ticks.set(self.ticks.get().wrapping_add(1));
        if self.ticks.get().is_multiple_of(TICKS_PER_UPDATE) {
            self.refresh();
        }
    }
}

pub fn run(context: Context) -> Outcome {
    let failed = |error: PlatformError| Problem::Fatal(format!("無法開視窗：{error}"));
    let window = AppWindow::new().map_err(failed)?;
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
    });
    events::bind(&window, &gui);
    dialogs::bind(&window, &gui);
    gui.refresh();
    gui.rescan();

    let timer = Timer::default();
    let ticking = Rc::clone(&gui);
    timer.start(TimerMode::Repeated, TICK, move || ticking.tick());
    window.run().map_err(failed)
}
