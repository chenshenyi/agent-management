//! 狀態列右邊：系統效能與不休眠。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use slint::ComponentHandle as _;

use super::super::view::list;
use crate::actions::system;
use crate::gui::Gui;
use crate::gui::ui::{AppWindow, System};
use crate::model::panel::AwakeMode;
use crate::model::performance::{Sampler, Snapshot, lines, percent};
use crate::system::awake::Awake;

#[derive(Debug)]
pub struct Monitor {
    sampler: Arc<Mutex<Sampler>>,
    results: (Sender<Snapshot>, Receiver<Snapshot>),
    awake: RefCell<Awake>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self { sampler: Arc::default(), results: mpsc::channel(), awake: RefCell::default() }
    }
}

/// 在背景讀一次
pub fn sample(monitor: &Monitor) {
    let sampler = Arc::clone(&monitor.sampler);
    let sender = monitor.results.0.clone();
    drop(thread::spawn(move || {
        // 上一次還沒讀完就跳過這次
        if let Ok(mut held) = sampler.try_lock() {
            // 接收端關閉代表視窗已經關了
            sender.send(system::record(&mut held)).unwrap_or_default();
        }
    }));
}

/// 有新讀值就放上視窗
pub fn apply(gui: &Gui) {
    let Some(snapshot) = gui.system.results.1.try_iter().last() else {
        return;
    };
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<System<'_>>();
        page.set_cpu(percent(snapshot.cpu_usage).into());
        page.set_lines(list(lines(&snapshot).into_iter().map(Into::into).collect()));
    }
}

const fn name(mode: AwakeMode) -> &'static str {
    match mode {
        AwakeMode::Off => "off",
        AwakeMode::Display => "display",
        AwakeMode::System => "system",
    }
}

pub fn set_awake(gui: &Gui, mode: AwakeMode) {
    let outcome = gui.system.awake.borrow_mut().set(mode);
    if let Err(problem) = outcome {
        gui.say(&problem.to_string());
    }
    if let Some(window) = gui.window.upgrade() {
        window.global::<System<'_>>().set_awake(name(gui.system.awake.borrow().mode()).into());
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<System<'_>>();
    let choosing = Rc::clone(gui);
    // 選目前已經開著的那一項就是關掉
    page.on_toggle_awake(move |wanted| {
        let mode = match wanted.as_str() {
            "display" => AwakeMode::Display,
            "system" => AwakeMode::System,
            _ => AwakeMode::Off,
        };
        let current = choosing.system.awake.borrow().mode();
        set_awake(&choosing, if current == mode { AwakeMode::Off } else { mode });
    });
    let opening = Rc::clone(gui);
    page.on_open_activity_monitor(move || {
        if let Err(problem) = system::open_activity_monitor() {
            opening.say(&problem.to_string());
        }
    });
}
