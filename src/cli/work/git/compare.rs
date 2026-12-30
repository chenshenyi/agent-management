//! `git compare`：Git 分頁「跟父分支比」那一區。

use serde_json::{Value, json};

use super::print_diff;
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::worktree::compare;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trn;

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
                        "added": added, "removed": removed, "uncommitted": uncommitted });
    let total = trn!(
        count = found.files.len(),
        "Compared with {base}: {count} file, +{added} −{removed}"
            | "Compared with {base}: {count} files, +{added} −{removed}",
        base = against.name,
        added,
        removed
    );
    let mut lines = vec![total];
    lines.extend(found.files.iter().map(|one| {
        let counts = one.counts.map_or_else(String::new, |(more, less)| format!("  +{more} −{less}"));
        format!("{}  {}{counts}", one.file.status.letter(), one.file.path)
    }));
    if uncommitted {
        lines.push(tr("Changes that are not committed yet are not included").to_owned());
    }
    output.emit(&value, &lines);
    Ok(())
}
