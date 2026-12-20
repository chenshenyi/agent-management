//! `system` 命令。

use serde_json::json;

use crate::actions::system;
use crate::cli::output::Output;
use am_core::problem::Outcome;
use am_system::performance::lines;
use am_system::status::open_activity_monitor;

pub fn show(output: Output, activity_monitor: bool) -> Outcome {
    if activity_monitor {
        return open_activity_monitor();
    }
    let snapshot = system::measure();
    let text = lines(&snapshot);
    output.emit(&json!({ "cpu": snapshot.cpu_usage, "lines": text }), &text);
    Ok(())
}
