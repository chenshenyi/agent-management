//! 分頁在背景做的一件事（連網、等 claude）：同時只做一件，做完的結果等分頁下次被問時取走。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use am_core::problem::Outcome;
use am_plugin::Query;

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

    /// 測試用：當作做完了
    #[cfg(test)]
    pub(super) fn finish(&self, outcome: Result<String, String>) {
        self.lock().done = Some(outcome);
    }

    pub(super) fn busy(&self) -> Option<&'static str> {
        self.lock().busy
    }

    pub(super) fn take(&self) -> Option<Result<String, String>> {
        self.lock().done.take()
    }
}

/// 背景那件事做完說的話：只在它那個資料夾看得到，留到使用者在那裡做下一個動作
#[derive(Debug, Default)]
pub(super) struct Told {
    place: PathBuf,
    text: String,
}

impl Told {
    /// 在這個資料夾開始做一件事
    pub(super) fn start(&mut self, place: &Path) {
        place.clone_into(&mut self.place);
        self.text.clear();
    }

    pub(super) fn put(&mut self, text: String) {
        self.text = text;
    }

    pub(super) fn here(&self, place: &Path) -> bool {
        self.place == place
    }

    /// 使用者又做了什麼就收掉
    pub(super) fn follow(&mut self, place: &Path, query: &Query) {
        if self.here(place) && (query.action.is_some() || query.item.is_some()) {
            self.text.clear();
        }
    }

    pub(super) fn line(&self, place: &Path) -> Option<String> {
        Some(self.text.clone()).filter(|text| self.here(place) && !text.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use am_plugin::Query;

    use super::Told;

    #[test]
    fn what_was_said_stays_in_its_folder_until_the_next_action_there() {
        let (shop, blog) = (Path::new("/shop"), Path::new("/blog"));
        let act = Query { action: Some("tree".to_owned()), ..Query::default() };
        let mut told = Told::default();
        told.start(shop);
        told.put("Pushed".to_owned());
        told.follow(shop, &Query::default());
        told.follow(blog, &act);
        assert_eq!((told.line(shop).as_deref(), told.line(blog)), (Some("Pushed"), None));
        told.follow(shop, &act);
        assert_eq!(told.line(shop), None);
    }
}
