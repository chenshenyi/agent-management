//! 合併的卡片符不符合設定的條件：在背景問網站，記一陣子。送出前還會再問一次，這裡只是先讓使用者看到。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::{Context, approval};
use crate::model::approval::{Item, kind};

/// 多久重問一次
const FRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct Answer {
    asking: bool,
    at: Option<Instant>,
    /// 問的時候設定的條件；改了要重問
    requires: Vec<String>,
    reason: Option<String>,
}

/// 項目的代號 → 還不能合併的原因
#[derive(Debug, Default)]
pub(super) struct Ready(Arc<Mutex<BTreeMap<String, Answer>>>);

impl Ready {
    /// 還不能核可的原因；不必檢查、還沒問到或問不到是 `None`
    pub(super) fn blocked(&self, context: &Context, item: &Item) -> Option<String> {
        if !item.state.waiting() || !kind::merges(&item.kind) {
            return None;
        }
        let requires = approval::requires(context);
        if requires.is_empty() {
            return None;
        }
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let known = all.entry(item.id.clone()).or_default();
        let same = known.requires == requires;
        let reason = known.reason.clone().filter(|_| same);
        if !known.asking && (!same || known.at.is_none_or(|at| at.elapsed() >= FRESH)) {
            known.asking = true;
            let (shared, context, item) = (Arc::clone(&self.0), context.clone(), item.clone());
            drop(thread::spawn(move || {
                let found = approval::blocked(&context, &item).unwrap_or_default();
                let answer = Answer { asking: false, at: Some(Instant::now()), requires, reason: found };
                shared.lock().unwrap_or_else(PoisonError::into_inner).insert(item.id, answer);
            }));
        }
        drop(all);
        reason
    }

    /// 還在問：主程式稍後再問一次
    pub(super) fn asking(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).values().any(|one| one.asking)
    }
}
