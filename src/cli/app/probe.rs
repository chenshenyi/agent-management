//! 量視窗兩段工作的耗時，給 bench/ 用。

use std::collections::BTreeSet;
use std::time::Instant;

use serde_json::json;

use crate::actions::session::attention;
use crate::actions::web::pages;
use crate::actions::{Context, worktree};
use crate::cli::output::Output;
use crate::model::workspace::tree;
use am_core::problem::Outcome;

/// 掃描一次（視窗在背景做），再做一次每秒的更新（視窗在 UI 執行緒做）
pub fn probe(context: &Context, output: Output) -> Outcome {
    let started = Instant::now();
    let snapshot = worktree::snapshot(context)?;
    let scan = started.elapsed();
    let updating = Instant::now();
    let mut sessions = Vec::new();
    for one in context.store.list()? {
        let state = context.store.state(&one.id)?;
        sessions.push((one, state));
    }
    drop(attention::collect(context, &sessions));
    let lines = tree::lines(&snapshot, &context.workspace.load()?, &sessions, &pages::list(context)?, &BTreeSet::new());
    let tick = updating.elapsed();
    let value = json!({ "scan_ms": scan.as_millis(), "tick_ms": tick.as_millis(), "rows": lines.len() });
    output.emit(&value, &[value.to_string()]);
    Ok(())
}
