//! 狀態列的系統效能。

use std::time::{Duration, Instant};

use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_plugin::{Action, Method, Plugin, Query, Response};

use crate::metrics;
use crate::performance::{Sampler, lines, percent};
use am_core::locale::tr;
use am_core::trf;

const ACTIVITY_MONITOR: &str = "activity-monitor";

/// # Errors
///
/// 打不開。
pub fn open_activity_monitor() -> Outcome {
    let status = paths::command("open")
        .args(["-a", "Activity Monitor"])
        .status()
        .map_err(|error| Problem::Fatal(trf!("Could not run open: {error}", error)))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(tr("Could not open Activity Monitor").to_owned())) }
}

/// 速率要跟上一次的讀值比，所以讀值留在這裡
#[derive(Debug, Default)]
pub struct Status {
    sampler: Sampler,
}

impl Plugin for Status {
    fn interval(&self) -> Duration {
        Duration::from_secs(2)
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method == Method::Action {
            if query.action.as_deref() == Some(ACTIVITY_MONITOR) {
                open_activity_monitor().map_err(|problem| problem.to_string())?;
            }
            return Ok(Response::default());
        }
        let snapshot = self.sampler.record(metrics::read(), Instant::now());
        Ok(Response {
            text: format!("CPU {}", percent(snapshot.cpu_usage)),
            lines: lines(&snapshot),
            actions: vec![Action {
                id: ACTIVITY_MONITOR.to_owned(),
                title: tr("Open Activity Monitor…").to_owned(),
                checked: false,
                ..Action::default()
            }],
            ..Response::default()
        })
    }
}
