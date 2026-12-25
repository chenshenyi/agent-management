//! `git blame` 與 `git history`。

use serde_json::{Value, json};

use crate::actions::inspect::Target;
use crate::actions::worktree::blame;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::Outcome;

pub(super) fn lines(output: Output, target: &Target, path: &str) -> Outcome {
    let found = blame::lines(target, path)?;
    let numbered = || found.iter().zip(1_usize..);
    let value: Vec<Value> = numbered()
        .map(|(line, number)| {
            let known = line.committed();
            json!({ "line": number, "hash": known.then_some(&line.hash), "author": known.then_some(&line.author),
                    "date": known.then(|| blame::date(line)), "summary": known.then_some(&line.summary),
                    "text": line.text })
        })
        .collect();
    let printed: Vec<String> = numbered()
        .map(|(line, number)| {
            let who = if line.committed() {
                format!("{}  {}  {}", line.short(), blame::date(line), line.author)
            } else {
                tr("Not committed yet").to_owned()
            };
            format!("{number}  {who}  | {}", line.text)
        })
        .collect();
    output.emit(&Value::Array(value), &printed);
    Ok(())
}

pub(super) fn history(output: Output, target: &Target, path: &str, limit: usize) -> Outcome {
    super::print_commits(output, &blame::history(target, path, limit)?);
    Ok(())
}
