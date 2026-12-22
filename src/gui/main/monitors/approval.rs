//! 等待核可的紅點：背景看清單檔有沒有變，算出各資料夾還有幾項等著使用者。

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use slint::ComponentHandle as _;

use crate::actions::session::attention::{self, Entry};
use crate::actions::{Context, approval};
use crate::gui::Gui;
use crate::gui::addons::ChipText;
use crate::gui::ui::Inspector;
use crate::model::approval::Item;
use am_core::trf;

/// 檔案沒變也多久重讀一次：送到一半中斷的要靠時間才看得出來
const RELOAD: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct Monitor {
    waiting: Mutex<Vec<Item>>,
    /// 上次讀的時候檔案的修改時間與當下的時間
    read: Mutex<Option<(Option<SystemTime>, Instant)>>,
    busy: AtomicBool,
    changed: AtomicBool,
}

impl Monitor {
    fn refresh(self: &Arc<Self>, context: &Context) {
        let stamp = fs::metadata(context.approvals.path()).and_then(|one| one.modified()).ok();
        let current = self.read.lock().is_ok_and(|read| {
            read.is_some_and(|(seen, at)| seen == stamp && at.elapsed() < RELOAD) || self.busy.load(Ordering::Acquire)
        });
        if current || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let (this, context) = (Arc::clone(self), context.clone());
        drop(thread::spawn(move || {
            // 讀不懂的檔案在分頁上會說原因；這裡照舊的數字
            if let Ok(mut found) = approval::list(&context, None) {
                found.retain(|one| one.state.waiting());
                if let Ok(mut waiting) = this.waiting.lock()
                    && *waiting != found
                {
                    *waiting = found;
                    this.changed.store(true, Ordering::Release);
                }
            }
            if let Ok(mut read) = this.read.lock() {
                *read = Some((stamp, Instant::now()));
            }
            this.busy.store(false, Ordering::Release);
        }));
    }

    /// 讀過至少一次了
    pub fn loaded(&self) -> bool {
        self.read.lock().is_ok_and(|read| read.is_some())
    }

    /// 等著核可的項目，給待處理總覽
    pub fn entries(&self) -> Vec<Entry> {
        self.waiting.lock().map_or_default(|all| attention::approvals(&all))
    }

    /// 側欄卡片上的「待核可 N」：算在最裡面的那個 repo 或 worktree，不重複算在外層
    pub fn add_chips(&self, targets: &[PathBuf], chips: &mut BTreeMap<PathBuf, Vec<ChipText>>) {
        let Ok(waiting) = self.waiting.lock() else {
            return;
        };
        let mut counts: BTreeMap<&PathBuf, usize> = BTreeMap::new();
        for item in waiting.iter() {
            let owner =
                targets.iter().filter(|one| item.directory.starts_with(one)).max_by_key(|one| one.as_os_str().len());
            if let Some(owner) = owner {
                let count = counts.entry(owner).or_default();
                *count = count.saturating_add(1);
            }
        }
        for (path, count) in counts {
            let chip = ChipText { text: trf!("Approvals: {count}", count), tone: "danger".to_owned() };
            chips.entry(path.clone()).or_default().push(chip);
        }
    }
}

/// 每個 tick：分頁按鈕上的數字跟著目前的資料夾，側欄有變才重畫
pub fn tick(gui: &Gui) {
    let enabled = gui.enabled("approval");
    if enabled {
        gui.approvals.refresh(&gui.context.borrow());
    }
    let directory = gui.inspector.borrow().directory().filter(|_| enabled);
    let count = directory.map_or(0, |directory| {
        gui.approvals.waiting.lock().map_or(0, |all| all.iter().filter(|one| one.shown_in(&directory)).count())
    });
    if let Some(window) = gui.window.upgrade() {
        window.global::<Inspector<'_>>().set_approvals(i32::try_from(count).unwrap_or(i32::MAX));
    }
    if gui.approvals.changed.swap(false, Ordering::AcqRel) {
        gui.refresh();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::Monitor;
    use crate::model::approval::Item;

    #[test]
    fn an_item_is_counted_on_the_innermost_card() {
        let monitor = Monitor::default();
        *monitor.waiting.lock().unwrap() = ["/w/api", "/w/api/src", "/w/api/tree/x", "/elsewhere"]
            .map(|directory| Item { directory: directory.into(), ..Item::default() })
            .to_vec();
        let mut chips = BTreeMap::new();
        monitor.add_chips(&["/w/api".into(), "/w/api/tree/x".into(), "/w/ap".into()], &mut chips);
        let texts: Vec<(PathBuf, String)> = chips.into_iter().map(|(path, all)| (path, all[0].text.clone())).collect();
        assert_eq!(
            texts,
            [("/w/api".into(), "Approvals: 2".to_owned()), ("/w/api/tree/x".into(), "Approvals: 1".to_owned())]
        );
    }
}
