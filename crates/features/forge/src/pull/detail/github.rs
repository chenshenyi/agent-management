//! GitHub 的：一次 GraphQL 問完。

use std::path::Path;

use serde_json::{Value, json};

use super::{Detail, Opinion, Reviewer};
use crate::MrState;
use crate::address::Address;
use crate::api::Site;
use crate::board::github::{job_in, login};
use crate::board::{Entry, Fact, text};
use crate::pull::talk;
use crate::runs::{Job, Status, lasted};
use crate::{Forge, github};
use am_core::locale::tr;

const QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){\
number title body url state isDraft viewerDidAuthor author{login} headRefName headRefOid baseRefName isCrossRepository \
mergeable mergeStateStatus reviewDecision updatedAt changedFiles autoMergeRequest{enabledAt} \
labels(first:100){nodes{name}} assignees(first:30){nodes{login}} milestone{title} \
reviewRequests(first:30){nodes{requestedReviewer{... on User{login} ... on Bot{login} ... on Mannequin{login} ... on Team{combinedSlug}}}} \
latestReviews(first:50){nodes{author{login} state}} \
closingIssuesReferences(first:20){nodes{number title url}} \
commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){totalCount nodes{__typename \
... on CheckRun{name status conclusion detailsUrl startedAt completedAt checkSuite{workflowRun{workflow{name}}}} \
... on StatusContext{context state targetUrl description}}}}}}} \
reviewThreads(last:100){totalCount nodes{id isResolved isOutdated path line diffSide comments(first:50){nodes{databaseId viewerDidAuthor author{login} body url createdAt}}}} \
reviews(last:50){nodes{databaseId viewerDidAuthor author{login} body url createdAt}} \
comments(last:100){totalCount nodes{databaseId viewerDidAuthor author{login} body url createdAt}}}}}";

fn list<'value>(value: &'value Value, pointer: &str) -> impl Iterator<Item = &'value Value> + use<'value> {
    value.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}

/// 請了還沒看的在前，接著看過的；又被請了一次的算還沒看
fn reviewers(request: &Value) -> Vec<Reviewer> {
    let asked = list(request, "/reviewRequests/nodes").filter_map(|one| {
        let who = one.get("requestedReviewer")?;
        let name = Some(login(who)).filter(|name| !name.is_empty()).unwrap_or_else(|| text(who, "combinedSlug"));
        (!name.is_empty()).then_some(Reviewer { name, opinion: Opinion::Asked, removable: true })
    });
    let mut found: Vec<Reviewer> = asked.collect();
    for one in list(request, "/latestReviews/nodes") {
        let name = one.get("author").map_or_default(login);
        let opinion = match text(one, "state").as_str() {
            "APPROVED" => Opinion::Approved,
            "CHANGES_REQUESTED" => Opinion::ChangesRequested,
            // 作廢的意見不算數，只知道看過
            _ => Opinion::Commented,
        };
        if !name.is_empty() && !found.iter().any(|known| known.name == name) {
            found.push(Reviewer { name, opinion, removable: false });
        }
    }
    found
}

fn check(one: &Value) -> Job {
    let filled = |text: String| Some(text).filter(|text| !text.is_empty());
    if text(one, "__typename") == "StatusContext" {
        let word = text(one, "state").to_lowercase();
        // commit status 的 `error` 是失敗，`expected` 是還沒回報
        let status = match word.as_str() {
            "error" => Status::Failed,
            "expected" => Status::Waiting,
            other => Status::of(other),
        };
        let url = text(one, "targetUrl");
        return Job { name: text(one, "context"), url, status, state: status.label(&word), ..Job::default() };
    }
    let word = filled(text(one, "conclusion")).unwrap_or_else(|| text(one, "status")).to_lowercase();
    let status = Status::of(&word);
    let url = text(one, "detailsUrl");
    let (started, ended) = (text(one, "startedAt"), filled(text(one, "completedAt")));
    let workflow = one.pointer("/checkSuite/workflowRun/workflow/name").and_then(Value::as_str);
    Job {
        id: job_in(&url).parse().unwrap_or_default(),
        name: text(one, "name"),
        stage: workflow.unwrap_or_default().to_owned(),
        url,
        status,
        state: status.label(&word),
        seconds: if status == Status::Waiting { None } else { lasted(&started, ended.as_deref()) },
        ..Job::default()
    }
}

/// 離合併還差什麼；關掉或合併過的沒有
fn facts(request: &Value, state: MrState) -> Vec<Fact> {
    if state != MrState::Open {
        return Vec::new();
    }
    let fact = |text: &str, tone| Fact { text: text.to_owned(), tone };
    let blocked = match text(request, "reviewDecision").as_str() {
        "CHANGES_REQUESTED" => Some(fact(tr("Review: changes requested"), "danger")),
        "REVIEW_REQUIRED" => Some(fact(tr("Review: nobody has approved yet"), "warning")),
        _ => None,
    };
    let status = text(request, "mergeStateStatus");
    let conflict = text(request, "mergeable") == "CONFLICTING" || status == "DIRTY";
    let merging = match status.as_str() {
        _ if conflict => Some(fact(tr("Conflicts with the target branch"), "danger")),
        "BLOCKED" if blocked.is_none() => {
            Some(fact(tr("The rules of the repo do not allow merging yet: a review or a check is missing"), "warning"))
        }
        "CLEAN" | "HAS_HOOKS" => Some(fact(tr("Ready to merge"), "success")),
        "UNSTABLE" => Some(fact(tr("Can be merged, but not every check has passed"), "warning")),
        _ => None,
    };
    blocked.into_iter().chain(merging).collect()
}

fn read(value: &Value, address: &Address) -> Option<Detail> {
    let request = value.pointer("/data/repository/pullRequest").filter(|one| one.is_object())?;
    let state = github::state(request)?;
    let every =
        |pointer: &str, key: &str| -> Vec<String> { list(request, pointer).map(|one| text(one, key)).collect() };
    let rollup = request.pointer("/commits/nodes/0/commit/statusCheckRollup");
    let closes = list(request, "/closingIssuesReferences/nodes").map(|one| Entry {
        reference: format!("#{}", one.get("number").and_then(Value::as_u64).unwrap_or_default()),
        title: text(one, "title"),
        url: text(one, "url"),
        ..Entry::default()
    });
    // 超過一次問得到的：說出來，不要看起來像全部
    let more =
        |pointer: &str, asked: u64| request.pointer(pointer).and_then(Value::as_u64).is_some_and(|total| total > asked);
    let cut = more("/reviewThreads/totalCount", 100) || more("/comments/totalCount", 100);
    let many = rollup.and_then(|one| one.pointer("/contexts/totalCount")).and_then(Value::as_u64);
    let notes = [
        cut.then(|| tr("This MR has a lot of comments; only the latest ones are listed").to_owned()),
        many.is_some_and(|total| total > 100).then(|| tr("Only the first 100 checks are listed").to_owned()),
    ];
    Some(Detail {
        address: address.clone(),
        url: text(request, "url"),
        title: text(request, "title"),
        body: text(request, "body"),
        author: request.get("author").map_or_default(login),
        mine: flag(request, "viewerDidAuthor"),
        state,
        branch: text(request, "headRefName"),
        base: text(request, "baseRefName"),
        head: text(request, "headRefOid"),
        fork: flag(request, "isCrossRepository"),
        updated: text(request, "updatedAt"),
        files: request.get("changedFiles").and_then(Value::as_u64).unwrap_or_default(),
        labels: every("/labels/nodes", "name"),
        assignees: every("/assignees/nodes", "login"),
        milestone: request.get("milestone").map_or_default(|one| text(one, "title")),
        reviewers: reviewers(request),
        facts: facts(request, state),
        behind: state.is_open() && text(request, "mergeStateStatus") == "BEHIND",
        auto_merge: state.is_open() && request.get("autoMergeRequest").is_some_and(Value::is_object),
        checks: rollup.map_or_default(|one| list(one, "/contexts/nodes").map(check).collect()),
        closes: closes.collect(),
        talks: talk::github(request),
        problems: notes.into_iter().flatten().collect(),
    })
}

pub(super) fn detail(directory: &Path, address: &Address) -> Result<Detail, String> {
    let (owner, name) = address.path.split_once('/').unwrap_or_default();
    let asked = json!({ "query": QUERY, "variables": { "owner": owner, "name": name, "number": address.number } });
    let found = Site::on(directory, Forge::GitHub, &address.host).graphql(&asked)?;
    read(&found, address).ok_or_else(|| tr("Could not understand the answer of gh").to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::read;
    use crate::MrState;
    use crate::address::Address;
    use crate::pull::detail::Opinion;
    use crate::runs::Status;

    fn answer(request: &Value) -> Value {
        json!({ "data": { "repository": { "pullRequest": request } } })
    }

    #[test]
    fn everything_about_a_pull_request_is_read_at_once() {
        let mut request = json!({
            "number": 7, "title": "t", "body": "b", "url": "https://github.com/o/r/pull/7", "state": "OPEN",
            "isDraft": false, "viewerDidAuthor": true, "author": { "login": "mei" }, "headRefName": "f",
            "headRefOid": "abc", "baseRefName": "main", "mergeable": "MERGEABLE", "mergeStateStatus": "BEHIND",
            "reviewDecision": "REVIEW_REQUIRED", "autoMergeRequest": { "enabledAt": "t" }, "labels": { "nodes": [{ "name": "bug" }] },
            "milestone": { "title": "1.0" }, "assignees": { "nodes": [{ "login": "mei" }] },
            "reviewRequests": { "nodes": [
                { "requestedReviewer": { "login": "lin" } }, { "requestedReviewer": { "combinedSlug": "o/core" } },
                { "requestedReviewer": null },
            ] },
            "latestReviews": { "nodes": [
                { "author": { "login": "lin" }, "state": "CHANGES_REQUESTED" },
                { "author": { "login": "kai" }, "state": "APPROVED" },
                { "author": { "login": "ana" }, "state": "DISMISSED" },
            ] },
        });
        let contexts = json!([
                { "__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE",
                  "detailsUrl": "https://github.com/o/r/actions/runs/1/job/22",
                  "startedAt": "2027-01-01T00:00:00Z", "completedAt": "2027-01-01T00:01:30Z",
                  "checkSuite": { "workflowRun": { "workflow": { "name": "CI" } } } },
                { "__typename": "CheckRun", "name": "lint", "status": "IN_PROGRESS", "conclusion": null },
                { "__typename": "StatusContext", "context": "deploy", "state": "ERROR", "targetUrl": "https://x/1" },
        ]);
        let rollup = json!({ "statusCheckRollup": { "contexts": { "nodes": contexts } } });
        request["commits"] = json!({ "nodes": [{ "commit": rollup }] });
        request["closingIssuesReferences"] = json!({ "nodes": [{ "number": 3, "title": "i", "url": "u" }] });
        request["comments"] = json!({ "totalCount": 120, "nodes": [] });
        let address = Address::named("github.com/o/r#7").unwrap();
        let found = read(&answer(&request), &address).unwrap();
        let said: Vec<(&str, Opinion, bool)> =
            found.reviewers.iter().map(|one| (one.name.as_str(), one.opinion, one.removable)).collect();
        // 又請了一次的不算他上次的意見
        assert_eq!(
            said,
            [
                ("lin", Opinion::Asked, true),
                ("o/core", Opinion::Asked, true),
                ("kai", Opinion::Approved, false),
                ("ana", Opinion::Commented, false),
            ]
        );
        let checks: Vec<(u64, &str, Status, Option<u64>)> =
            found.checks.iter().map(|one| (one.id, one.stage.as_str(), one.status, one.seconds)).collect();
        assert_eq!(checks[0], (22, "CI", Status::Failed, Some(90)));
        assert_eq!((checks[1].2, checks[2].2), (Status::Running, Status::Failed));
        assert!(found.auto_merge && found.waiting().is_some());
        assert!(found.mine && found.behind && found.running() && found.state == MrState::Open);
        assert_eq!((found.labels.len(), found.milestone.as_str(), found.closes.len()), (1, "1.0", 1));
        assert_eq!((found.facts.len(), found.problems.len(), found.reference().as_str()), (1, 1, "#7"));
        assert!(read(&answer(&Value::Null), &address).is_none(), "not found is an error, not an empty MR");
    }

    #[test]
    fn a_closed_one_says_nothing_about_merging() {
        let request = json!({ "state": "CLOSED", "autoMergeRequest": {}, "mergeStateStatus": "DIRTY", "title": "t" });
        let found = read(&answer(&request), &Address::named("github.com/o/r#7").unwrap()).unwrap();
        assert!(found.facts.is_empty() && !found.behind && !found.auto_merge);
    }
}
