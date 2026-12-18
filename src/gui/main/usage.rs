//! 底部狀態列與用量頁：背景掃描對話紀錄，好了放上視窗。

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use slint::{ComponentHandle as _, SharedString};

use super::view::{list, short};
use crate::actions::{Context, usage};
use crate::gui::Gui;
use crate::gui::ui::{AppWindow, LimitRow, Usage, UsageRow};
use crate::model::usage::quota::Quota;
use crate::model::usage::{Report, Scanner, Share, compact};

/// 用量頁看幾天
pub const DAYS: u16 = 14;
/// 額度超過多久就自動重查
const QUOTA_AGE: Duration = Duration::from_secs(120);

#[derive(Debug, Default)]
pub struct Monitor {
    scanner: Mutex<Scanner>,
    ready: Mutex<Option<Report>>,
    busy: AtomicBool,
    /// 正在查額度
    asking: AtomicBool,
    asked: Mutex<Option<Instant>>,
    /// `/usage` 被送給模型過：不再自動查，只有按「重新整理」才查
    spent: AtomicBool,
    /// 最近一次查額度失敗的原因
    problem: Mutex<Option<String>>,
}

fn publish(monitor: &Monitor, context: &Context) {
    if let Ok(mut scanner) = monitor.scanner.lock() {
        let report = usage::report(context, &mut scanner, DAYS);
        if let Ok(mut ready) = monitor.ready.lock() {
            *ready = Some(report);
        }
    }
}

/// 在背景更新一次；上一次還沒做完就不重複做。額度隔一陣子才重查
pub fn refresh(monitor: &Arc<Monitor>, context: Context) {
    let stale = monitor.asked.lock().is_ok_and(|asked| asked.is_none_or(|at| at.elapsed() >= QUOTA_AGE));
    if stale && !monitor.spent.load(Ordering::Acquire) {
        ask(monitor, context.clone());
    }
    if monitor.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let monitor = Arc::clone(monitor);
    drop(thread::spawn(move || {
        publish(&monitor, &context);
        monitor.busy.store(false, Ordering::Release);
    }));
}

/// 馬上重查額度，查完重新整理畫面
fn ask(monitor: &Arc<Monitor>, context: Context) {
    if monitor.asking.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Ok(mut asked) = monitor.asked.lock() {
        *asked = Some(Instant::now());
    }
    let monitor = Arc::clone(monitor);
    drop(thread::spawn(move || {
        let outcome = usage::refresh_quota(&context);
        monitor.spent.store(outcome.as_ref().is_err_and(|error| error.spent), Ordering::Release);
        if let Ok(mut problem) = monitor.problem.lock() {
            *problem = outcome.err().map(|error| error.reason);
        }
        monitor.asking.store(false, Ordering::Release);
        publish(&monitor, &context);
    }));
}

/// 打開用量頁或按「重新整理」
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let gui = Rc::clone(gui);
    window.global::<Usage<'_>>().on_reload(move || {
        let context = gui.context.borrow().clone();
        ask(&gui.usage, context.clone());
        refresh(&gui.usage, context);
        if let Some(shown) = gui.window.upgrade() {
            shown.global::<Usage<'_>>().set_loading(true);
        }
    });
}

fn limit_rows(quota: &Quota, now: i64) -> Vec<LimitRow> {
    quota
        .limits
        .iter()
        .map(|one| LimitRow {
            name: one.label().into(),
            percent: format!("{:.0}", one.percent).parse::<f32>().unwrap_or_default(),
            resets: usage::resets(one.resets_at, now).into(),
            tokens: format!(
                "本機這段期間：輸出 {} · 輸入 {} · 快取寫入 {} · 快取讀取 {}",
                compact(one.tokens.output),
                compact(one.tokens.input),
                compact(one.tokens.cache_write),
                compact(one.tokens.cache_read)
            )
            .into(),
        })
        .collect()
}

/// 狀態列左邊的額度摘要與更新時間
fn summary(quota: &Quota) -> String {
    let parts: Vec<String> = quota.limits.iter().map(|one| format!("{} {:.0}%", one.label(), one.percent)).collect();
    if parts.is_empty() {
        return String::new();
    }
    format!("{}（{} 更新）　｜　", parts.join(" · "), usage::clock(quota.updated_at))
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
    let used = report.quota.as_ref().map_or_default(summary);
    let now = Timestamp::now().as_second();
    let problem = gui.usage.problem.lock().ok().and_then(|one| one.clone());
    let updated = report.quota.as_ref().map(|one| format!("更新時間 {}", usage::stamp(one.updated_at)));
    let updated = match problem {
        Some(reason) => format!("{}　更新失敗：{reason}", updated.unwrap_or_default()),
        None => updated.unwrap_or_else(|| "查詢中…".to_owned()),
    };
    page.set_updated(updated.into());
    page.set_loading(gui.usage.asking.load(Ordering::Acquire));
    page.set_limits(list(report.quota.as_ref().map_or_default(|one| limit_rows(one, now))));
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
