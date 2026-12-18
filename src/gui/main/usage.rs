//! 底部狀態列與用量頁：背景掃描對話紀錄，好了放上視窗。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use slint::{ComponentHandle as _, SharedString};

use super::view::{list, short};
use crate::actions::{Context, usage};
use crate::gui::Gui;
use crate::gui::ui::{Usage, UsageRow};
use crate::model::usage::{Report, Scanner, Share, compact};

/// 用量頁看幾天
pub const DAYS: u16 = 14;

#[derive(Debug, Default)]
pub struct Monitor {
    scanner: Mutex<Scanner>,
    ready: Mutex<Option<Report>>,
    busy: AtomicBool,
}

/// 在背景更新一次；上一次還沒做完就不重複做
pub fn refresh(monitor: &Arc<Monitor>, context: Context) {
    if monitor.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let monitor = Arc::clone(monitor);
    drop(thread::spawn(move || {
        if let Ok(mut scanner) = monitor.scanner.lock() {
            let report = usage::report(&context, &mut scanner, DAYS);
            if let Ok(mut ready) = monitor.ready.lock() {
                *ready = Some(report);
            }
        }
        monitor.busy.store(false, Ordering::Release);
    }));
}

fn rows(shares: &[Share], name: impl Fn(&str) -> SharedString) -> Vec<UsageRow> {
    let most = shares.iter().map(|one| one.tokens.fresh()).max().unwrap_or_default().max(1);
    shares
        .iter()
        .map(|one| {
            // 千分之幾就夠畫長條了
            let share = one.tokens.fresh().saturating_mul(1000).checked_div(most).unwrap_or_default();
            UsageRow {
                name: name(&one.name),
                value: compact(one.tokens.fresh()).into(),
                detail: format!("輸出 {} · 快取讀取 {}", compact(one.tokens.output), compact(one.tokens.cache_read))
                    .into(),
                share: f32::from(u16::try_from(share).unwrap_or_default()) / 1000.0,
            }
        })
        .collect()
}

/// 有新結果就放上視窗
pub fn apply(gui: &Gui) {
    let Some(report) = gui.usage.ready.lock().ok().and_then(|mut ready| ready.take()) else {
        return;
    };
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let context = gui.context.borrow();
    let page = window.global::<Usage<'_>>();
    let today = report.today;
    let quota = usage::quota(&report);
    let used = if quota.is_empty() { String::new() } else { format!("額度 {quota}　｜　") };
    page.set_status(
        format!(
            "{used}今日 token　輸出 {} · 輸入 {} · 快取寫入 {} · 快取讀取 {}",
            compact(today.output),
            compact(today.input),
            compact(today.cache_write),
            compact(today.cache_read)
        )
        .into(),
    );
    page.set_days(list(rows(&report.days, |name| name.into())));
    page.set_models(list(rows(&report.models, |name| name.into())));
    page.set_projects(list(rows(&report.projects, |path| short(&context, path.as_ref()))));
}
