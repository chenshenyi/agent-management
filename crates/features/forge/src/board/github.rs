//! GitHub 的總覽：全部用 `gh`。

use std::path::Path;
use std::thread;

use serde_json::Value;

use super::feedback::{Check, Comment, Note, joined};
use super::pending::{Reason, Unread, number as plain, settle};
use super::{Board, Current, Entry, Fact, REQUESTS, fact, landed, text};
use crate::api::Site;
use crate::pull::github::requested;
use crate::pull::notes::{self, LINE, SUMMARY, TALK};
use crate::tracker::issue::{self, Ticket};
use crate::{Forge, MrState, github, run};
use am_core::locale::tr;
use am_core::trf;

const CURRENT: &str = "number,title,state,isDraft,url,reviewDecision,statusCheckRollup,mergeable,closingIssuesReferences,baseRefName,mergeCommit,headRefOid";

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

fn state(value: &Value) -> MrState {
    github::state(value).unwrap_or_default()
}

fn request(value: &Value) -> Entry {
    Entry { reference: number(value), title: text(value, "title"), url: text(value, "url"), ..Entry::default() }
}

/// 開啟中清單的一列；`asked` 是請使用者 review 的網址
fn listed(value: &Value, asked: &[String]) -> Entry {
    let state = state(value);
    let entry = request(value).listed(state, value.get("author").map_or_default(login));
    let mine = value.get("viewerDidAuthor").and_then(Value::as_bool).unwrap_or_default();
    let decision = text(value, "reviewDecision");
    let opinions: Vec<String> = nodes(value, "latestOpinionatedReviews").map(|one| text(one, "state")).collect();
    let said = |wanted: &str| decision == wanted || opinions.iter().any(|one| one == wanted);
    let checks = value.pointer("/commits/nodes/0/commit/statusCheckRollup").map_or_default(|one| text(one, "state"));
    let requested = asked.contains(&entry.url);
    let mut reasons = Vec::new();
    reasons.extend(requested.then_some(Reason::ReviewRequested));
    reasons.extend((mine && said("CHANGES_REQUESTED")).then_some(Reason::ChangesRequested));
    reasons.extend((mine && ["FAILURE", "ERROR"].contains(&checks.as_str())).then_some(Reason::ChecksFailed));
    let reviewed = said("APPROVED") || said("CHANGES_REQUESTED");
    // 沒規定要 review 的 repo 網站不說還缺，自己看有沒有人表示過意見
    let waiting = state == MrState::Open && !requested && !reviewed;
    reasons.extend(waiting.then_some(Reason::WaitingForReview));
    Entry { reasons, ..entry }
}

/// 會關掉的 issue 的標題：`gh pr view` 只給號碼，所以有的時候另外問；問不到就只寫號碼
fn titles(directory: &Path, value: &Value) -> Vec<Entry> {
    let closes = value.get("closingIssuesReferences").and_then(Value::as_array).is_some_and(|all| !all.is_empty());
    let found = if closes { issue::recent(directory, Forge::GitHub) } else { Ok(Vec::new()) };
    let entry = |one: Ticket| Entry { reference: one.reference, title: one.title, url: one.url, ..Entry::default() };
    found.unwrap_or_default().into_iter().map(entry).collect()
}

/// 失敗的、還沒跑完的與全部的檢查各有幾個；沒有檢查是 `None`
pub fn rollup(value: &Value) -> Option<(usize, usize, usize)> {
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
    (total > 0).then_some((failed, waiting, total))
}

/// 檢查的總結
fn checks(value: &Value) -> Option<Fact> {
    let (failed, waiting, total) = rollup(value)?;
    Some(if failed > 0 {
        fact(trf!("Checks: {failed}/{total} failed", failed, total), "danger")
    } else if waiting > 0 {
        fact(trf!("Checks: {waiting}/{total} running", waiting, total), "warning")
    } else {
        fact(trf!("Checks: {total} passed", total), "success")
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
reviewThreads(last:100){nodes{isResolved path line diffSide comments(first:20){nodes{databaseId viewerDidAuthor author{login} body url}}}}\
reviews(last:20){nodes{databaseId viewerDidAuthor author{login} body url}} comments(last:20){nodes{databaseId viewerDidAuthor author{login} body url}}}}}";

fn nodes<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    value.get(key).and_then(|one| one.get("nodes")).and_then(Value::as_array).into_iter().flatten()
}

/// 還沒解決的留言串、review 的總評，與 MR 下面的留言
fn comments(value: &Value) -> Vec<Comment> {
    let Some(request) = value.pointer("/data/repository/pullRequest") else {
        return Vec::new();
    };
    let note = |kind: &str, one: &Value| Note {
        id: one.get("databaseId").map_or_default(|number| notes::id(kind, number)),
        author: one.get("author").map_or_default(login),
        body: text(one, "body"),
        mine: one.get("viewerDidAuthor").and_then(Value::as_bool).unwrap_or_default(),
    };
    let threads = nodes(request, "reviewThreads")
        .filter(|one| !one.get("isResolved").and_then(Value::as_bool).unwrap_or_default())
        .filter_map(|one| {
            let found = joined(nodes(one, "comments").map(|said| note(LINE, said)).collect())?;
            let url = nodes(one, "comments").next().map_or_default(|said| text(said, "url"));
            let line = one.get("line").and_then(Value::as_u64);
            Some(Comment { url, path: text(one, "path"), line, removed: text(one, "diffSide") == "LEFT", ..found })
        });
    let plain = [("reviews", SUMMARY), ("comments", TALK)].into_iter().flat_map(|(key, kind)| {
        nodes(request, key)
            .filter_map(move |one| Some(Comment { url: text(one, "url"), ..joined(vec![note(kind, one)])? }))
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
    let merged = value.pointer("/mergeCommit/oid").and_then(Value::as_str).unwrap_or_default().to_owned();
    let base = text(value, "baseRefName");
    facts.extend((!merged.is_empty()).then(|| landed(&base, &merged)));
    Current {
        request: request(value).marked(state(value)),
        open: state(value).is_open(),
        base,
        head: text(value, "headRefOid"),
        merged,
        facts,
        closes,
        failed: failures(value),
        comments: Vec::new(),
    }
}

const OPEN: &str = "query($owner:String!,$name:String!,$count:Int!){repository(owner:$owner,name:$name){\
pullRequests(states:OPEN,first:$count,orderBy:{field:UPDATED_AT,direction:DESC}){totalCount nodes{number title state isDraft url viewerDidAuthor \
author{login} reviewDecision latestOpinionatedReviews(first:20){nodes{state}} commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

/// 開啟中的 MR，最近有動靜的在前，與總共有幾個
fn open(directory: &Path) -> Result<Value, String> {
    let (count, wanted) = (format!("count={REQUESTS}"), format!("query={OPEN}"));
    let arguments = ["api", "graphql", "-F", "owner={owner}", "-F", "name={repo}", "-F", &count, "-f", &wanted];
    let found: Value = serde_json::from_str(&query(directory, &arguments)?).map_err(|error| error.to_string())?;
    let requests = found.pointer("/data/repository/pullRequests").cloned();
    requests.ok_or_else(|| tr("Could not understand the answer of gh").to_owned())
}

const LANDED: &str = "query($owner:String!,$name:String!,$base:String!){repository(owner:$owner,name:$name){\
pullRequests(states:MERGED,baseRefName:$base,first:10,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{number title url mergeCommit{oid}}}}}";

/// 最近合併進 `branch` 的 MR
fn merged(directory: &Path, branch: &str) -> Result<Vec<Entry>, String> {
    let (base, wanted) = (format!("base={branch}"), format!("query={LANDED}"));
    let arguments = ["api", "graphql", "-F", "owner={owner}", "-F", "name={repo}", "-f", &base, "-f", &wanted];
    let found: Value = serde_json::from_str(&query(directory, &arguments)?).map_err(|error| error.to_string())?;
    let all = found.pointer("/data/repository/pullRequests/nodes").and_then(Value::as_array);
    let entry = |one: &Value| {
        let commit = one.pointer("/mergeCommit/oid").and_then(Value::as_str).unwrap_or_default();
        Entry { note: commit.chars().take(7).collect(), tone: "muted", ..request(one) }
    };
    Ok(all.into_iter().flatten().map(entry).collect())
}

/// 還沒讀的 MR 通知
fn unread(directory: &Path) -> Result<Vec<Unread>, String> {
    let found = Site::here(directory, Forge::GitHub).get("notifications?per_page=100");
    Ok(notified(&found.map_err(|problem| trf!("Could not read the notifications: {problem}", problem))?))
}

fn notified(value: &Value) -> Vec<Unread> {
    let read = |one: &Value| {
        let subject = one.get("subject").filter(|subject| text(subject, "type") == "PullRequest")?;
        let url = text(subject, "url");
        let number = url.rsplit('/').next().filter(|number| !number.is_empty())?;
        let web = one.get("repository").map_or_default(|place| text(place, "html_url"));
        Some(Unread {
            id: plain(one, "id"),
            url: format!("{web}/pull/{number}"),
            reference: format!("#{number}"),
            title: text(subject, "title"),
        })
    };
    value.as_array().into_iter().flatten().filter_map(read).collect()
}

/// 目前分支的 MR；這個分支沒有 pull request 時 `gh pr view` 是失敗的
fn of_branch(directory: &Path, branch: &str) -> Option<(Value, Result<Vec<Comment>, String>)> {
    let found = query(directory, &["pr", "view", branch, "--json", CURRENT]).ok();
    let value: Value = serde_json::from_str(&found?).ok()?;
    let number = value.get("number").and_then(Value::as_u64).filter(|_| state(&value).is_open());
    let said = number.map_or(Ok(Vec::new()), |number| feedback(directory, None, number).map(|(all, _)| all));
    Some((value, said))
}

pub fn fetch(directory: &Path, branch: &str) -> Result<Board, String> {
    // 互不相依的一起問
    let (listed_all, asked, unread, current_one, landed) = thread::scope(|scope| {
        let landed = scope.spawn(|| if branch.is_empty() { Ok(Vec::new()) } else { merged(directory, branch) });
        let asked = scope.spawn(|| requested(directory));
        let unread = scope.spawn(|| unread(directory));
        let current = scope.spawn(|| if branch.is_empty() { None } else { of_branch(directory, branch) });
        let all = open(directory);
        (
            all,
            asked.join().unwrap_or_else(|_panic| Err(tr("The query failed").to_owned())),
            unread.join().unwrap_or_else(|_panic| Err(tr("The query failed").to_owned())),
            current.join().unwrap_or_default(),
            landed.join().unwrap_or_else(|_panic| Err(tr("The query failed").to_owned())),
        )
    });
    let all = listed_all?;
    let mut board = Board { branch: branch.to_owned(), ..Board::default() };
    let asked: Vec<String> = match asked {
        Ok(found) => found.into_iter().map(|one| one.url).collect(),
        Err(problem) => {
            board.problems.push(problem);
            Vec::new()
        }
    };
    board.requests =
        all.get("nodes").and_then(Value::as_array).into_iter().flatten().map(|one| listed(one, &asked)).collect();
    if all
        .get("totalCount")
        .and_then(Value::as_u64)
        .is_some_and(|total| usize::try_from(total).is_ok_and(|total| total > REQUESTS))
    {
        board.problems.push(trf!("Only the {count} MRs that changed last are listed", count = REQUESTS));
    }
    let unread = unread.unwrap_or_else(|problem| {
        board.problems.push(problem);
        Vec::new()
    });
    settle(&mut board, unread);
    board.merged = landed.unwrap_or_else(|problem| {
        board.problems.push(problem);
        Vec::new()
    });
    if let Some((value, said)) = current_one {
        let mut found = current(&value, &titles(directory, &value));
        match said {
            Ok(comments) => found.comments = comments,
            Err(problem) => board.problems.push(problem),
        }
        board.current = Some(found);
    }
    Ok(board)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::pending::Reason;
    use super::{Entry, comments, current, failures, listed, notified};

    #[test]
    fn an_mr_says_why_it_needs_someone() {
        let made = |mine: bool, draft: bool, decision: &str, opinions: &[&str], checks: &str| {
            let opinions: Vec<_> = opinions.iter().map(|one| json!({ "state": one })).collect();
            json!({ "number": 7, "title": "t", "state": "OPEN", "isDraft": draft, "url": "u", "viewerDidAuthor": mine,
                "author": { "login": "mei" }, "reviewDecision": decision,
                "latestOpinionatedReviews": { "nodes": opinions },
                "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": checks } } }] } })
        };
        let why = |value, asked: &[String]| listed(&value, asked).reasons;
        let asked = ["u".to_owned()];
        assert_eq!(why(made(false, false, "REVIEW_REQUIRED", &[], "FAILURE"), &asked), [Reason::ReviewRequested]);
        assert_eq!(why(made(false, false, "", &[], ""), &[]), [Reason::WaitingForReview]);
        assert_eq!(why(made(false, true, "", &[], ""), &[]), []);
        assert_eq!(why(made(false, false, "", &["APPROVED"], ""), &[]), []);
        assert_eq!(
            why(made(true, false, "CHANGES_REQUESTED", &[], "FAILURE"), &[]),
            [Reason::ChangesRequested, Reason::ChecksFailed]
        );
    }

    #[test]
    fn only_notifications_about_mrs_are_unread_mrs() {
        let one = |kind: &str| {
            json!({ "id": "31", "repository": { "html_url": "https://github.com/o/r" },
            "subject": { "type": kind, "title": "t", "url": "https://api.github.com/repos/o/r/pulls/9" } })
        };
        let found = notified(&json!([one("PullRequest"), one("Issue")]));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].id.as_str(), found[0].url.as_str()), ("31", "https://github.com/o/r/pull/9"));
    }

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
