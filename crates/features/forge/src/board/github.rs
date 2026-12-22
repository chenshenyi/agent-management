//! GitHub 的總覽：全部用 `gh`。

use std::path::Path;

use serde_json::Value;

use super::{Board, Current, Entry, Fact, LIMIT, array, fact, text};
use crate::{github, run};

const CURRENT: &str =
    "number,title,state,isDraft,url,reviewDecision,statusCheckRollup,mergeable,closingIssuesReferences";

fn query(directory: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = github::tool(directory);
    command.args(args);
    run(command).map_err(|problem| format!("gh：{problem}"))
}

fn number(value: &Value) -> String {
    format!("#{}", value.get("number").and_then(Value::as_u64).unwrap_or_default())
}

fn login(value: &Value) -> String {
    value.get("login").and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn request(value: &Value) -> Entry {
    let draft = value.get("isDraft").and_then(Value::as_bool).unwrap_or_default();
    let (note, tone) = match (text(value, "state").as_str(), draft) {
        ("MERGED", _) => ("已合併".to_owned(), "accent"),
        ("CLOSED", _) => ("已關閉".to_owned(), "danger"),
        (_, true) => ("草稿".to_owned(), "muted"),
        _ => (value.get("author").map(login).filter(|one| !one.is_empty()).unwrap_or_else(|| "開啟".to_owned()), ""),
    };
    Entry { reference: number(value), title: text(value, "title"), url: text(value, "url"), note, tone }
}

fn issue(value: &Value) -> Entry {
    let assignees = value.get("assignees").and_then(Value::as_array);
    let note = assignees.into_iter().flatten().map(login).collect::<Vec<_>>().join("、");
    Entry { reference: number(value), title: text(value, "title"), url: text(value, "url"), note, tone: "" }
}

/// 檢查的總結；沒有檢查是 `None`
fn checks(value: &Value) -> Option<Fact> {
    let all = value.get("statusCheckRollup")?.as_array()?;
    // CheckRun 有 `conclusion`（還沒完是空的），StatusContext 有 `state`
    let results: Vec<String> = all
        .iter()
        .map(|one| Some(text(one, "conclusion")).filter(|it| !it.is_empty()).unwrap_or_else(|| text(one, "state")))
        .collect();
    let count = |wanted: &[&str]| results.iter().filter(|one| wanted.contains(&one.as_str())).count();
    let failed = count(&["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE"]);
    let waiting = count(&["", "PENDING", "EXPECTED"]);
    let total = results.len();
    (total > 0).then(|| {
        if failed > 0 {
            fact(format!("檢查：{failed}／{total} 失敗"), "danger")
        } else if waiting > 0 {
            fact(format!("檢查：{waiting}／{total} 進行中"), "warning")
        } else {
            fact(format!("檢查：{total} 項通過"), "success")
        }
    })
}

fn current(value: &Value, issues: &[Entry]) -> Current {
    let mut facts: Vec<Fact> = checks(value).into_iter().collect();
    facts.extend(match text(value, "reviewDecision").as_str() {
        "APPROVED" => Some(fact("review：已核准", "success")),
        "CHANGES_REQUESTED" => Some(fact("review：要求修改", "danger")),
        "REVIEW_REQUIRED" => Some(fact("review：還沒有人核准", "warning")),
        _ => None,
    });
    if text(value, "mergeable") == "CONFLICTING" {
        facts.push(fact("跟目標分支有衝突", "danger"));
    }
    let closing = value.get("closingIssuesReferences").and_then(Value::as_array);
    let closes = closing
        .into_iter()
        .flatten()
        .map(|one| {
            let reference = number(one);
            let known = issues.iter().find(|issue| issue.reference == reference).cloned();
            known.unwrap_or_else(|| Entry { reference, url: text(one, "url"), ..Entry::default() })
        })
        .collect();
    let mut shown = request(value);
    if shown.tone.is_empty() {
        shown = Entry { note: "開啟".to_owned(), tone: "success", ..shown };
    }
    Current { request: shown, facts, closes }
}

pub fn fetch(directory: &Path, branch: &str) -> Result<Board, String> {
    let limit = LIMIT.to_string();
    let listed = query(
        directory,
        &["pr", "list", "--state", "open", "--limit", &limit, "--json", "number,title,state,isDraft,url,author"],
    )?;
    let mut board = Board {
        branch: branch.to_owned(),
        requests: array(&listed)?.iter().map(request).collect(),
        ..Board::default()
    };
    let issues = query(
        directory,
        &["issue", "list", "--state", "open", "--limit", &limit, "--json", "number,title,url,assignees"],
    );
    match issues.and_then(|json| array(&json)) {
        Ok(found) => board.issues = found.iter().map(issue).collect(),
        Err(problem) => board.problems.push(problem),
    }
    if !branch.is_empty() {
        // 這個分支沒有 pull request 時 `gh pr view` 是失敗的
        let found = query(directory, &["pr", "view", branch, "--json", CURRENT]).ok();
        let value = found.and_then(|json| serde_json::from_str::<Value>(&json).ok());
        board.current = value.map(|value| current(&value, &board.issues));
    }
    Ok(board)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Entry, current};

    #[test]
    fn sums_up_checks_review_and_linked_issues() {
        let value = json!({
            "number": 7, "title": "t", "state": "OPEN", "isDraft": false, "url": "u",
            "reviewDecision": "CHANGES_REQUESTED", "mergeable": "CONFLICTING",
            "statusCheckRollup": [{ "conclusion": "SUCCESS" }, { "conclusion": "FAILURE" }, { "state": "PENDING" }],
            "closingIssuesReferences": [{ "number": 3, "url": "i3" }, { "number": 4, "url": "i4" }],
        });
        let known = [Entry { reference: "#3".to_owned(), title: "bug".to_owned(), ..Entry::default() }];
        let found = current(&value, &known);
        let facts: Vec<&str> = found.facts.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(facts, ["檢查：1／3 失敗", "review：要求修改", "跟目標分支有衝突"]);
        assert_eq!((found.request.reference.as_str(), found.request.note.as_str()), ("#7", "開啟"));
        let closes: Vec<(&str, &str)> =
            found.closes.iter().map(|one| (one.reference.as_str(), one.title.as_str())).collect();
        assert_eq!(closes, [("#3", "bug"), ("#4", "")]);
    }
}
