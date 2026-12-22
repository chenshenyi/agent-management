//! 分頁在背景做的一件事（連網、等 claude）：同時只做一件，做完的結果等分頁下次被問時取走。

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use am_core::problem::Outcome;

#[derive(Debug, Default)]
struct Progress {
    /// 正在做什麼（畫面上的一行）；沒在做是 `None`
    busy: Option<&'static str>,
    done: Option<Result<String, String>>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Shared(Arc<Mutex<Progress>>);

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Progress> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 已經在做就不做第二件
    pub(super) fn start(&self, what: &'static str, work: impl FnOnce() -> Outcome<String> + Send + 'static) {
        {
            let mut state = self.lock();
            if state.busy.is_some() {
                return;
            }
            state.busy = Some(what);
        }
        let shared = self.clone();
        drop(thread::spawn(move || {
            let outcome = work().map_err(|problem| problem.to_string());
            let mut state = shared.lock();
            state.busy = None;
            state.done = Some(outcome);
        }));
    }

    pub(super) fn busy(&self) -> Option<&'static str> {
        self.lock().busy
    }

    pub(super) fn take(&self) -> Option<Result<String, String>> {
        self.lock().done.take()
    }
}
