//! 背景工作：在別的執行緒做，做完回 UI 執行緒（`tick::finish_jobs` 收）。

use std::thread;

use slint::{ComponentHandle as _, SharedString};

use super::Gui;
use super::ui::Dialogs;
use crate::actions::Context;
use am_core::locale::tr;

/// 做完後要在 UI 執行緒做的事
pub type Finished = Box<dyn FnOnce(&Gui) + Send>;

impl Gui {
    pub fn set_busy(&self, label: &str) {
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
    pub fn spawn<T: Send + 'static>(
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
    pub fn background<T: Send + 'static>(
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
