//! `cleanup`：跟右側欄「清理」分頁同一組動作。

use std::path::{PathBuf, absolute};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::cleanup::{self, Group, Scope, explain};
use crate::actions::fileops::move_to_trash;
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::plugins::size_text;
use am_clean::Item;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_core::{trf, trn};

#[derive(Debug, Args)]
pub struct Cleanup {
    /// Paths the list shows; other paths are refused
    paths: Vec<PathBuf>,
    /// All imported repos and their worktrees
    #[arg(long, conflicts_with_all = ["home", "dir"])]
    all: bool,
    /// Caches of development tools in the user folder
    #[arg(long, conflicts_with = "dir")]
    home: bool,
    /// The repo this folder is in, with its worktrees; the current folder when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Move the given paths to the Trash (only a preview without it)
    #[arg(long, requires = "paths")]
    apply: bool,
}

fn seconds(at: SystemTime) -> i64 {
    i64::try_from(at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()).unwrap_or(i64::MAX)
}

fn value(item: &Item, offered: bool, suggested: bool) -> Value {
    json!({
        "path": item.path,
        "bytes": item.bytes,
        "used": item.used.map(seconds),
        "active": item.active.map(seconds),
        "recognized": item.origin.safe(),
        "reason": explain(item.origin),
        "repository": item.repository,
        "shared": item.shared,
        "offered": offered,
        "suggested": suggested,
    })
}

fn line(item: &Item, mark: &str) -> String {
    let used = item.used.map_or_else(String::new, |at| ago(seconds(at)));
    let path = item.path.display();
    let shared = if item.shared > 0 {
        let about = trn!(
            count = item.shared,
            "{count} worktree uses it through a link" | "{count} worktrees use it through a link"
        );
        format!(" · {about}")
    } else {
        String::new()
    };
    format!("  {mark} {:>8}  {path}  ({used} · {}{shared})", size_text(item.bytes), explain(item.origin))
}

fn indented(text: &str) -> String {
    format!("    {text}")
}

fn shown(group: &Group, now: SystemTime) -> (Value, Vec<String>) {
    let place = group.checkout.as_ref();
    let title =
        place.map_or_else(|| tr("User folder").to_owned(), |one| format!("{}  {}", one.path.display(), one.branch));
    let mut lines = vec![title];
    let mut items = Vec::new();
    for item in &group.items {
        let (offered, suggested) = (group.offered(item), group.suggested(item, now));
        items.push(value(item, offered, suggested));
        lines.push(line(
            item,
            if suggested {
                "*"
            } else if offered {
                " "
            } else {
                "-"
            },
        ));
    }
    if group.small > 0 {
        lines.push(indented(&trf!("Smaller than 1 MB, not listed: {count}", count = group.small)));
    }
    lines.extend(group.working.then(|| indented(tr("An agent is working here, so nothing can be cleaned now"))));
    lines.extend(group.problem.iter().map(|problem| indented(problem)));
    let value = json!({
        "path": place.map(|one| &one.path),
        "branch": place.map(|one| &one.branch),
        "items": items,
        "small": group.small,
        "working": group.working,
        "problem": group.problem,
    });
    (value, lines)
}

fn list(context: &Context, output: Output, scope: &Scope) -> Outcome {
    let groups = cleanup::scan(context, scope, &AtomicBool::new(false), |_| ())?;
    let now = SystemTime::now();
    let (values, mut lines): (Vec<_>, Vec<_>) = groups.iter().map(|one| shown(one, now)).unzip();
    if groups.iter().any(|one| !one.items.is_empty()) {
        lines.push(vec![tr("*: recognized and not used for a week. -: cannot be cleaned here").to_owned()]);
    }
    output.emit(&Value::Array(values), &lines.concat());
    Ok(())
}

impl Cleanup {
    pub fn run(self, context: &Context, output: Output) -> Outcome {
        let Self { paths, all, home, dir, apply } = self;
        if paths.is_empty() {
            let scope = match (all, home) {
                (true, _) => Scope::All,
                (_, true) => Scope::Home,
                _ => Scope::Folder(folder(dir)?),
            };
            return list(context, output, &scope);
        }
        // 沒帶 `--apply` 時照樣檢查每一個，只是不移走
        let paths: Vec<_> = paths.iter().map(|one| absolute(one).unwrap_or_else(|_| one.clone())).collect();
        let done = cleanup::remove(context, &paths, |path| if apply { move_to_trash(path) } else { Ok(()) });
        let items: Vec<_> = done.items.iter().map(|one| json!({ "path": one.path, "bytes": one.bytes })).collect();
        let mut lines: Vec<_> = done.items.iter().map(|one| line(one, " ")).collect();
        lines.push(if apply { done.summary() } else { tr(" (preview; add --apply to do it)").to_owned() });
        lines.extend(done.problems.iter().cloned());
        output.emit(&json!({ "items": items, "problems": done.problems, "applied": apply }), &lines);
        if done.items.is_empty() {
            return Err(Problem::Refused(tr("None of these can be cleaned").to_owned()));
        }
        Ok(())
    }
}
