//! `system` 命令。

use serde_json::json;

use crate::actions::system;
use crate::cli::output::Output;
use crate::model::performance::lines;
use crate::system::problem::Outcome;

pub fn show(output: Output, activity_monitor: bool) -> Outcome {
    if activity_monitor {
        return system::open_activity_monitor();
    }
    let snapshot = system::measure();
    let text = lines(&snapshot);
    output.emit(&json!({ "cpu": snapshot.cpu_usage, "lines": text }), &text);
    Ok(())
}
