//! 視窗的定時工作：收背景結果、到時間就重讀。

use std::sync::Arc;

use super::main::monitors::{system, usage};
use super::main::{completion, external};
use super::{Gui, addons, inspector};

/// 每幾個 tick 重讀一次 session 狀態
const TICKS_PER_UPDATE: u32 = 5;
/// 每幾個 tick 更新一次用量
const TICKS_PER_USAGE: u32 = 150;
/// 每幾個 tick 讀一次系統效能
const TICKS_PER_SAMPLE: u32 = 10;

pub fn tick(gui: &Gui) {
    external::run_panel_commands(gui);
    gui.show_frame();
    if gui.pending_selection.replace(false) {
        gui.finish_selection();
    }
    // 背景查到新的 MR 或跟上游的差距：重畫側欄
    if gui.forge.take_changed() | gui.tracking.take_changed() {
        gui.refresh();
    }
    inspector::tick(gui);
    usage::apply(gui);
    system::apply(gui);
    completion::apply_results(gui);
    addons::apply(gui);
    if gui.ticks.get().is_multiple_of(TICKS_PER_UPDATE) {
        addons::poll(gui);
    }
    if gui.ticks.get().is_multiple_of(TICKS_PER_SAMPLE) && gui.enabled("system") {
        system::sample(&gui.system);
    }
    if gui.ticks.get().is_multiple_of(TICKS_PER_USAGE) && gui.enabled("usage") {
        usage::refresh(&gui.usage, gui.context.borrow().clone());
    }
    while let Ok(finished) = gui.jobs.1.try_recv() {
        gui.set_busy("");
        finished(gui);
    }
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
        if gui.due() {
            gui.refresh();
        }
    }
}
