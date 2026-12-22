//! GitLab 的總覽：走 `glab api` 打 REST API（欄位固定，不隨 `glab` 的輸出格式變）。

use std::path::Path;

use serde_json::Value;

use super::{Board, Current, Entry, Fact, LIMIT, array, fact, text};
use crate::{gitlab, run};
use am_core::locale::{tr, tr_in};
use am_core::trf;

fn query(directory: &Path, endpoint: &str) -> Result<String, String> {
    let mut command = gitlab::tool(directory);
    // `:id` 由 `glab` 換成這個 repo 的專案
    command.args(["api", &format!("projects/:id/{endpoint}")]);
    run(command).map_err(|problem| trf!("glab: {problem}", problem))
}

fn list(directory: &Path, endpoint: &str) -> Result<Vec<Value>, String> {
    array(&query(directory, endpoint)?)
}

fn number(value: &Value) -> u64 {
    value.get("iid").and_then(Value::as_u64).unwrap_or_default()
}

fn username(value: &Value) -> String {
    text(value, "username")
}

fn request(value: &Value) -> Entry {
    let draft = value.get("draft").and_then(Value::as_bool).unwrap_or_default();
    let (note, tone) = match (text(value, "state").as_str(), draft) {
        ("merged", _) => (tr("Merged").to_owned(), "accent"),
        ("closed", _) => (tr("Closed").to_owned(), "danger"),
        (_, true) => (tr("Draft").to_owned(), "muted"),
        _ => (
            value
                .get("author")
                .map(username)
                .filter(|one| !one.is_empty())
                .unwrap_or_else(|| tr_in("state", "Open").to_owned()),
            "",
        ),
    };
    let reference = format!("!{}", number(value));
    Entry { reference, title: text(value, "title"), url: text(value, "web_url"), note, tone }
}

fn issue(value: &Value) -> Entry {
    let assignees = value.get("assignees").and_then(Value::as_array);
    let note = assignees.into_iter().flatten().map(username).collect::<Vec<_>>().join(tr(", "));
    let reference = format!("#{}", number(value));
    Entry { reference, title: text(value, "title"), url: text(value, "web_url"), note, tone: "" }
}

/// pipeline 的狀態
fn pipeline(value: &Value) -> Option<Fact> {
    let found = value.get("head_pipeline").filter(|one| !one.is_null()).or_else(|| value.get("pipeline"))?;
    let status = found.get("status")?.as_str()?;
    Some(match status {
        "success" => fact(tr("Pipeline: passed"), "success"),
        "failed" => fact(tr("Pipeline: failed"), "danger"),
        "canceled" | "skipped" => fact(trf!("Pipeline: {status}", status), "muted"),
        _ => fact(trf!("Pipeline: running ({status})", status), "warning"),
    })
}

/// 能不能合併
fn mergeable(value: &Value) -> Option<Fact> {
    Some(match text(value, "detailed_merge_status").as_str() {
        "mergeable" => fact(tr("Ready to merge"), "success"),
        "not_approved" => fact(tr("Nobody has approved yet"), "warning"),
        "requested_changes" => fact(tr("Review: changes requested"), "danger"),
        "conflict" => fact(tr("Conflicts with the target branch"), "danger"),
        "discussions_not_resolved" => fact(tr("There are unresolved discussions"), "warning"),
        "need_rebase" => fact(tr("Needs a rebase"), "warning"),
        "ci_must_pass" => fact(tr("The pipeline has to pass first"), "warning"),
        "" | "not_open" | "draft_status" | "checking" | "unchecked" | "preparing" | "ci_still_running" => return None,
        other => fact(trf!("Cannot be merged yet ({other})", other), "warning"),
    })
}

fn current(value: &Value) -> Current {
    let mut shown = request(value);
    if shown.tone.is_empty() {
        shown = Entry { note: tr_in("state", "Open").to_owned(), tone: "success", ..shown };
    }
    let facts = pipeline(value).into_iter().chain(mergeable(value)).collect();
    let open = !matches!(text(value, "state").as_str(), "merged" | "closed");
    Current { request: shown, open, facts, closes: Vec::new() }
}

pub fn fetch(directory: &Path, branch: &str) -> Result<Board, String> {
    let listed = list(directory, &format!("merge_requests?state=opened&per_page={LIMIT}"))?;
    let mut board =
        Board { branch: branch.to_owned(), requests: listed.iter().map(request).collect(), ..Board::default() };
    match list(directory, &format!("issues?state=opened&per_page={LIMIT}")) {
        Ok(found) => board.issues = found.iter().map(issue).collect(),
        Err(problem) => board.problems.push(problem),
    }
    if branch.is_empty() {
        return Ok(board);
    }
    let latest = run(gitlab::command(directory, branch)).ok().and_then(|json| gitlab::parse(&json));
    let Some(latest) = latest else {
        return Ok(board);
    };
    let one = format!("merge_requests/{}", latest.number);
    let detail = query(directory, &one).and_then(|json| serde_json::from_str(&json).map_err(|error| error.to_string()));
    match detail {
        Ok(value) => {
            let mut found = current(&value);
            found.closes = list(directory, &format!("{one}/closes_issues"))
                .map_or_else(|_unsupported| Vec::new(), |all| all.iter().map(issue).collect());
            board.current = Some(found);
        }
        Err(problem) => board.problems.push(problem),
    }
    Ok(board)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::current;

    #[test]
    fn sums_up_the_pipeline_and_whether_it_can_merge() {
        let value = json!({
            "iid": 12, "title": "t", "state": "opened", "web_url": "u",
            "head_pipeline": { "status": "failed" }, "detailed_merge_status": "not_approved",
        });
        let found = current(&value);
        let facts: Vec<&str> = found.facts.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(facts, ["Pipeline: failed", "Nobody has approved yet"]);
        assert_eq!((found.request.reference.as_str(), found.request.note.as_str()), ("!12", "Open"));
    }
}
