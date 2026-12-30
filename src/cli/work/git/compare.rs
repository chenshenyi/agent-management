//! `git compare`：Git 分頁「跟父分支比」那一區。

use std::iter;

use serde_json::{Value, json};

use super::print_diff;
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::worktree::compare;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trn;

/// 那一句加上衝突的檔案
fn said(conflicts: &[String]) -> Vec<String> {
    let files = conflicts.iter().map(|path| format!("  {path}"));
    iter::once(compare::verdict(conflicts)).chain(files).collect()
}

/// `git branch merge --check`
pub(super) fn check(output: Output, target: &Target, name: &str) -> Outcome {
    let conflicts = compare::check_merge(target, name)?;
    let lines = conflicts
        .as_deref()
        .map_or_else(|| vec![tr("This version of git cannot tell whether merging would conflict").to_owned()], said);
    output.emit(&json!({ "conflicts": conflicts }), &lines);
    Ok(())
}

pub(super) fn run(
    context: &Context,
    output: Output,
    target: &Target,
    with: Option<&str>,
    file: Option<&str>,
) -> Outcome {
    let top = target.repository()?;
    let against = compare::against(context, top, with)?.ok_or_else(compare::nothing)?;
    let found = compare::compare(top, &against)?;
    if let Some(file) = file {
        print_diff(output, &inspect::show_file(target, &found.change, file)?);
        return Ok(());
    }
    let uncommitted = !inspect::status(target)?.changes.is_empty();
    let (added, removed) = found.totals();
    let files: Vec<Value> = found
        .files
        .iter()
        .map(|one| {
            json!({ "path": one.file.path, "original": one.file.original, "status": one.file.status.name(),
                    "added": one.counts.map(|counts| counts.0), "removed": one.counts.map(|counts| counts.1) })
        })
        .collect();
    let value = json!({ "base": against.name, "branch": against.branch, "commit": found.change, "files": files,
                        "added": added, "removed": removed, "uncommitted": uncommitted, "conflicts": found.conflicts, "behind": found.behind });
    let total = trn!(
        count = found.files.len(),
        "Compared with {base}: {count} file, +{added} −{removed}"
            | "Compared with {base}: {count} files, +{added} −{removed}",
        base = against.name,
        added,
        removed
    );
    let mut lines = vec![total];
    lines.extend(Some(compare::lag(found.behind)).filter(|one| !one.is_empty()));
    lines.extend(found.files.iter().map(|one| {
        let counts = one.counts.map_or_else(String::new, |(more, less)| format!("  +{more} −{less}"));
        format!("{}  {}{counts}", one.file.status.letter(), one.file.path)
    }));
    if let Some(conflicts) = &found.conflicts {
        lines.extend(said(conflicts));
    }
    if uncommitted {
        lines.push(tr("Changes that are not committed yet are not included").to_owned());
    }
    output.emit(&value, &lines);
    Ok(())
}
