//! GitHub 的總覽：全部用 `gh`。

use std::path::Path;

use serde_json::Value;

use super::feedback::{Check, Comment, joined};
use super::{Board, Current, Entry, Fact, LIMIT, array, fact, text};
use crate::{github, run};
use am_core::locale::{tr, tr_in};
use am_core::trf;

const CURRENT: &str =
    "number,title,state,isDraft,url,reviewDecision,statusCheckRollup,mergeable,closingIssuesReferences,baseRefName";

pub fn query(directory: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = github::tool(directory);
    command.args(args);
    run(command).map_err(|problem| trf!("gh: {problem}", problem))
}

fn number(value: &Value) -> String {
    format!("#{}", value.get("number").and_then(Value::as_u64).unwrap_or_default())
}

pub fn login(value: &Value) -> String {
    value.get("login").and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn request(value: &Value) -> Entry {
    let draft = value.get("isDraft").and_then(Value::as_bool).unwrap_or_default();
    let (note, tone) = match (text(value, "state").as_str(), draft) {
        ("MERGED", _) => (tr("Merged").to_owned(), "mr-merged"),
        ("CLOSED", _) => (tr("Closed").to_owned(), "mr-closed"),
        (_, true) => (tr("Draft").to_owned(), "mr-draft"),
        _ => (
            value
                .get("author")
                .map(login)
                .filter(|one| !one.is_empty())
                .unwrap_or_else(|| tr_in("state", "Open").to_owned()),
            "",
        ),
    };
    Entry { reference: number(value), title: text(value, "title"), url: text(value, "url"), note, tone }
}

fn issue(value: &Value) -> Entry {
    let assignees = value.get("assignees").and_then(Value::as_array);
    let note = assignees.into_iter().flatten().map(login).collect::<Vec<_>>().join(tr(", "));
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
    let failed = count(&FAILED);
    let waiting = count(&["", "PENDING", "EXPECTED"]);
    let total = results.len();
    (total > 0).then(|| {
        if failed > 0 {
            fact(trf!("Checks: {failed}/{total} failed", failed, total), "danger")
        } else if waiting > 0 {
            fact(trf!("Checks: {waiting}/{total} running", waiting, total), "warning")
        } else {
            fact(trf!("Checks: {total} passed", total), "success")
        }
    })
}

const FAILED: [&str; 6] = ["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE"];

/// 失敗的檢查；GitHub Actions 的網址是 `…/actions/runs/<run>/job/<job>`，有 job 才拿得到 log
fn failures(value: &Value) -> Vec<Check> {
    let all = value.get("statusCheckRollup").and_then(Value::as_array);
    let failed = |one: &&Value| ["conclusion", "state"].iter().any(|key| FAILED.contains(&text(one, key).as_str()));
    let first = |one: &Value, keys: [&str; 2]| {
        keys.iter().map(|key| text(one, key)).find(|found| !found.is_empty()).unwrap_or_default()
    };
    all.into_iter()
        .flatten()
        .filter(failed)
        .map(|one| {
            let url = first(one, ["detailsUrl", "targetUrl"]);
            let job = url.split_once("/actions/runs/").and_then(|(_, rest)| rest.split_once("/job/"));
            let job = job.map_or_default(|(_, job)| job.chars().take_while(char::is_ascii_digit).collect());
            Check { name: first(one, ["name", "context"]), url, job }
        })
        .collect()
}

const FEEDBACK: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){viewerDidAuthor \
reviewThreads(last:100){nodes{isResolved path line diffSide comments(first:20){nodes{author{login} body url}}}}\
reviews(last:20){nodes{author{login} body url}} comments(last:20){nodes{author{login} body url}}}}}";

fn nodes<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    value.get(key).and_then(|one| one.get("nodes")).and_then(Value::as_array).into_iter().flatten()
}

/// 還沒解決的留言串、review 的總評，與 MR 下面的留言
fn comments(value: &Value) -> Vec<Comment> {
    let Some(request) = value.pointer("/data/repository/pullRequest") else {
        return Vec::new();
    };
    let author = |one: &Value| one.get("author").map_or_default(login);
    let threads = nodes(request, "reviewThreads")
        .filter(|one| !one.get("isResolved").and_then(Value::as_bool).unwrap_or_default())
        .filter_map(|one| {
            let (who, body) = joined(nodes(one, "comments").map(|note| (author(note), text(note, "body"))))?;
            let url = nodes(one, "comments").next().map_or_default(|note| text(note, "url"));
            let line = one.get("line").and_then(Value::as_u64);
            let removed = text(one, "diffSide") == "LEFT";
            Some(Comment { url, author: who, path: text(one, "path"), line, removed, body })
        });
    let plain = nodes(request, "reviews").chain(nodes(request, "comments")).filter_map(|one| {
        let (who, body) = joined([(author(one), text(one, "body"))])?;
        Some(Comment { url: text(one, "url"), author: who, body, ..Comment::default() })
    });
    threads.chain(plain).collect()
}

/// MR 上的留言，與它是不是使用者自己開的。`place` 是（host、owner、repo），沒給就是 `directory` 這個 repo
#[expect(clippy::literal_string_with_formatting_args, reason = "`{owner}`、`{repo}` 是給 `gh` 換的，不是 Rust 的格式")]
pub fn feedback(directory: &Path, place: Option<[&str; 3]>, number: u64) -> Result<(Vec<Comment>, bool), String> {
    // `{owner}`、`{repo}` 由 `gh` 換成這個 repo 的
    let [host, owner, name] = place.unwrap_or(["", "{owner}", "{repo}"]);
    let (number, wanted) = (format!("number={number}"), format!("query={FEEDBACK}"));
    let (owner, name) = (format!("owner={owner}"), format!("name={name}"));
    // 名稱全是數字的 repo 不能被當成數字：給定的用 `-f`（照字面）
    let flag = if place.is_some() { "-f" } else { "-F" };
    let mut arguments = vec!["api", "graphql", flag, &owner, flag, &name, "-F", &number, "-f", &wanted];
    if !host.is_empty() {
        arguments.extend(["--hostname", host]);
    }
    let found = query(directory, &arguments)?;
    let value: Value = serde_json::from_str(&found).map_err(|error| error.to_string())?;
    let mine = value.pointer("/data/repository/pullRequest/viewerDidAuthor").and_then(Value::as_bool);
    Ok((comments(&value), mine.unwrap_or_default()))
}

fn current(value: &Value, issues: &[Entry]) -> Current {
    let mut facts: Vec<Fact> = checks(value).into_iter().collect();
    facts.extend(match text(value, "reviewDecision").as_str() {
        "APPROVED" => Some(fact(tr("Review: approved"), "success")),
        "CHANGES_REQUESTED" => Some(fact(tr("Review: changes requested"), "danger")),
        "REVIEW_REQUIRED" => Some(fact(tr("Review: nobody has approved yet"), "warning")),
        _ => None,
    });
    if text(value, "mergeable") == "CONFLICTING" {
        facts.push(fact(tr("Conflicts with the target branch"), "danger"));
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
        shown = Entry { note: tr_in("state", "Open").to_owned(), tone: "mr-open", ..shown };
    }
    Current {
        request: shown,
        open: text(value, "state") == "OPEN",
        base: text(value, "baseRefName"),
        facts,
        closes,
        failed: failures(value),
        comments: Vec::new(),
    }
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
        board.current = value.as_ref().map(|value| current(value, &board.issues));
        let number = value.as_ref().and_then(|value| value.get("number")).and_then(Value::as_u64);
        if let (Some(one), Some(number)) = (board.current.as_mut().filter(|one| one.open), number) {
            match feedback(directory, None, number) {
                Ok((comments, _)) => one.comments = comments,
                Err(problem) => board.problems.push(problem),
            }
        }
    }
    Ok(board)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Entry, comments, current, failures};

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
        assert_eq!(facts, ["Checks: 1/3 failed", "Review: changes requested", "Conflicts with the target branch"]);
        assert_eq!((found.request.reference.as_str(), found.request.note.as_str()), ("#7", "Open"));
        assert!(found.open);
        let closes: Vec<(&str, &str)> =
            found.closes.iter().map(|one| (one.reference.as_str(), one.title.as_str())).collect();
        assert_eq!(closes, [("#3", "bug"), ("#4", "")]);
    }

    #[test]
    fn failed_checks_keep_the_job_their_log_is_in() {
        let value = json!({ "statusCheckRollup": [
            { "name": "test", "conclusion": "FAILURE", "detailsUrl": "https://github.com/o/r/actions/runs/1/job/22?pr=3" },
            { "name": "lint", "conclusion": "SUCCESS", "detailsUrl": "https://github.com/o/r/actions/runs/1/job/23" },
            { "context": "ci/other", "state": "ERROR", "targetUrl": "https://ci.example.com/9" },
        ] });
        let found: Vec<(String, String)> = failures(&value).into_iter().map(|one| (one.name, one.job)).collect();
        assert_eq!(found, [("test", "22"), ("ci/other", "")].map(|(name, job)| (name.to_owned(), job.to_owned())));
    }

    #[test]
    fn only_open_threads_and_written_reviews_are_left() {
        let note =
            |who: &str, body: &str| json!({ "author": { "login": who }, "body": body, "url": format!("u/{who}") });
        let value = json!({ "data": { "repository": { "pullRequest": {
            "reviewThreads": { "nodes": [
                { "isResolved": true, "path": "a", "line": 1, "comments": { "nodes": [note("x", "舊的")] } },
                { "isResolved": false, "path": "b.rs", "line": 7, "comments": { "nodes": [note("mei", "這裡漏了"), note("kai", "對")] } },
                { "isResolved": false, "path": "c.rs", "line": null, "comments": { "nodes": [note("mei", "過期的行")] } },
            ] },
            "reviews": { "nodes": [note("mei", ""), note("kai", "整體不錯")] },
            "comments": { "nodes": [{ "author": null, "body": "ci", "url": "u" }] },
        } } } });
        let found: Vec<(String, String, String)> =
            comments(&value).into_iter().map(|one| (one.place(), one.author, one.body)).collect();
        let expected = [
            ("b.rs:7", "mei", "這裡漏了\n\nkai: 對"),
            ("c.rs", "mei", "過期的行"),
            ("", "kai", "整體不錯"),
            ("", "", "ci"),
        ];
        assert_eq!(found, expected.map(|(place, who, text)| (place.to_owned(), who.to_owned(), text.to_owned())));
        assert_eq!(comments(&json!({})), []);
    }
}
