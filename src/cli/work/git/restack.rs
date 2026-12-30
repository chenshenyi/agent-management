//! `git restack`：Git 分頁與側欄右鍵的「Restack…」。

use serde_json::{Value, json};

use super::say;
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::worktree::restack::{self, Preview};
use crate::cli::output::Output;
use am_core::problem::Outcome;
use am_git::branches::restack::{Commit, Forecast};

fn commits(found: &[Commit]) -> Value {
    found.iter().map(|one| json!({ "hash": one.hash, "subject": one.subject })).collect()
}

fn preview(output: Output, found: &Preview) {
    // `conflicts` 空陣列是沒有衝突，`null` 是看不出來
    let (conflicts, at) = match &found.forecast {
        Forecast::Clean => (Some(Vec::new()), None),
        Forecast::Conflicts(clash) => (Some(clash.files.clone()), Some(clash.commit.hash.clone())),
        Forecast::Unknown => (None, None),
    };
    let value = json!({
        "parent": found.parent, "branch": found.branch, "behind": found.plan.behind,
        "replay": commits(&found.plan.replay), "left_out": commits(&found.plan.left_out),
        "conflicts": conflicts, "conflict_at": at, "force_push": found.warning().is_some(),
        "blocked": found.blocked,
    });
    let mut lines = found.lines();
    lines.extend(found.warning().map(str::to_owned));
    lines.extend(found.blocked.clone());
    output.emit(&value, &lines);
}

pub(super) fn run(context: &Context, output: Output, target: &Target, check: bool) -> Outcome {
    let top = target.repository()?;
    if check {
        preview(output, &restack::preview(context, top)?);
    } else {
        say(output, restack::run(context, top)?);
    }
    Ok(())
}
