//! 視窗的定時工作：收背景結果、到時間就重讀。

use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use slint::{Timer, TimerMode};

use super::main::monitors::{approval, attention, usage};
use super::main::{completion, external};
use super::{Gui, addons, dialogs, inspector, settings};
use crate::actions::quick;

const TICK: Duration = Duration::from_millis(200);
/// 每幾個 tick 重讀一次 session 狀態
const TICKS_PER_UPDATE: u32 = 5;
/// 每幾個 tick 看一次快速指令的排程到了沒
const TICKS_PER_SCHEDULE: u32 = 50;
/// 每幾個 tick 更新一次用量
const TICKS_PER_USAGE: u32 = 150;

/// 開始定時工作；計時器丟掉就停了
pub fn start(gui: &Rc<Gui>) -> Timer {
    let timer = Timer::default();
    let gui = Rc::clone(gui);
    timer.start(TimerMode::Repeated, TICK, move || tick(&gui));
    timer
}

fn tick(gui: &Gui) {
    external::run_panel_commands(gui);
    gui.show_frame();
    if gui.pending_selection.replace(false) {
        gui.finish_selection(false);
    }
    // 背景查到新的 MR 或跟上游的差距：重畫側欄
    if gui.tracking.take_changed() {
        gui.refresh();
    }
    inspector::tick(gui);
    usage::apply(gui);
    approval::tick(gui);
    attention::tick(gui);
    completion::apply_results(gui);
    dialogs::jump::apply_results(gui);
    addons::apply(gui);
    if gui.ticks.get().is_multiple_of(TICKS_PER_UPDATE) {
        dialogs::worktree::show_setup(gui);
        addons::poll(gui);
        attention::ask(gui);
    }
    if gui.ticks.get().is_multiple_of(TICKS_PER_USAGE) && gui.enabled("usage") {
        usage::refresh(&gui.usage, gui.context.borrow().clone());
    }
    if gui.ticks.get().is_multiple_of(TICKS_PER_SCHEDULE) && gui.enabled("quick") {
        let context = gui.context.borrow().clone();
        // 沒能開始的原因記在那個指令上，分頁會顯示
        drop(thread::spawn(move || drop(quick::due::run_due(&context))));
    }
    if gui.ticks.get().is_multiple_of(TICKS_PER_USAGE) {
        settings::claude::check_sign_in(gui);
    }
    finish_jobs(gui);
    if let Ok(outcome) = gui.scanned.1.try_recv() {
        if let Some(window) = gui.window.upgrade() {
            window.set_scanning(false);
        }
        match outcome {
            Ok(snapshot) => {
                if !snapshot.errors.is_empty() {
                    gui.say(&snapshot.errors.join("\n"));
                }
                gui.snapshot.replace(Arc::new(snapshot));
                gui.fill_form();
                gui.refresh();
            }
            Err(problem) => gui.say(&problem.to_string()),
        }
    }
    gui.ticks.set(gui.ticks.get().wrapping_add(1));
    if gui.ticks.get().is_multiple_of(TICKS_PER_UPDATE) {
        external::follow_files(gui);
        inspector::follow_task(gui);
        if gui.due() {
            gui.refresh();
        }
    }
}

/// 背景做完的事回到畫面
pub fn finish_jobs(gui: &Gui) {
    while let Ok(finished) = gui.jobs.1.try_recv() {
        finished(gui);
    }
}
