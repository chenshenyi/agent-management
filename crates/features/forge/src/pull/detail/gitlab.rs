//! GitLab 的：REST 分成好幾個，互不相依的一起問。

use std::path::Path;
use std::thread;

use serde_json::Value;

use super::{Detail, Opinion, Reviewer};
use crate::address::Address;
use crate::api::Site;
use crate::board::gitlab::{mergeable, username};
use crate::board::{Entry, text};
use crate::cache::along;
use crate::pull::gitlab::{discussions, reviewers as asked};
use crate::pull::{auto, gitlab as pull, talk};
use crate::runs::{Jobs, gitlab::jobs};
use crate::{Forge, gitlab};
use am_core::locale::tr;

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

fn array<'value>(value: &'value Value, key: &str) -> impl Iterator<Item = &'value Value> + use<'value> {
    value.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// reviewer 與沒有被請、自己核准的人
fn reviewers(request: &Value, asked: &[pull::Reviewer], approvals: &Value) -> Vec<Reviewer> {
    let approved: Vec<String> =
        array(approvals, "approved_by").map(|one| one.get("user").map_or_default(username)).collect();
    let listed: Vec<String> = array(request, "reviewers").map(username).collect();
    let opinion = |name: &String| {
        let state = asked.iter().find(|one| one.name == *name).map_or("", |one| one.state.as_str());
        match state {
            _ if approved.contains(name) => Opinion::Approved,
            "requested_changes" => Opinion::ChangesRequested,
            "reviewed" => Opinion::Commented,
            _ => Opinion::Asked,
        }
    };
    let own = approved.iter().filter(|name| !listed.contains(name));
    let own = own.map(|name| Reviewer { name: name.clone(), opinion: Opinion::Approved, removable: false });
    let found = listed.iter().map(|name| Reviewer { name: name.clone(), opinion: opinion(name), removable: true });
    found.chain(own).collect()
}

/// 其他幾個問到的
#[derive(Default)]
struct Parts {
    approvals: Value,
    asked: Vec<pull::Reviewer>,
    discussions: Vec<Value>,
    closes: Value,
    jobs: Jobs,
    account: String,
}

fn read(request: &Value, parts: &Parts, address: &Address) -> Option<Detail> {
    let state = gitlab::state(request)?;
    let url = text(request, "web_url");
    let author = request.get("author").map_or_default(username);
    let closes = parts.closes.as_array().into_iter().flatten().map(|one| Entry {
        reference: format!("#{}", number(one, "iid")),
        title: text(one, "title"),
        url: text(one, "web_url"),
        ..Entry::default()
    });
    let status = text(request, "detailed_merge_status");
    Some(Detail {
        address: address.clone(),
        mine: !author.is_empty() && author == parts.account,
        author,
        state,
        title: text(request, "title"),
        body: text(request, "description"),
        branch: text(request, "source_branch"),
        base: text(request, "target_branch"),
        head: text(request, "sha"),
        fork: request.get("source_project_id") != request.get("target_project_id"),
        updated: text(request, "updated_at"),
        // `"12"`，太多時是 `"1000+"`
        files: text(request, "changes_count").trim_end_matches('+').parse().unwrap_or_default(),
        labels: array(request, "labels").filter_map(Value::as_str).map(str::to_owned).collect(),
        assignees: array(request, "assignees").map(username).collect(),
        milestone: request.get("milestone").map_or_default(|one| text(one, "title")),
        reviewers: reviewers(request, &parts.asked, &parts.approvals),
        facts: if state.is_open() { mergeable(request).into_iter().collect() } else { Vec::new() },
        behind: state.is_open() && (status == "need_rebase" || number(request, "diverged_commits_count") > 0),
        auto_merge: state.is_open() && auto::set_on_gitlab(request),
        checks: parts.jobs.jobs.clone(),
        closes: closes.collect(),
        talks: talk::gitlab(&parts.discussions, &url, &parts.account),
        problems: Vec::new(),
        url,
    })
}

pub(super) fn detail(directory: &Path, address: &Address) -> Result<Detail, String> {
    let site = Site::of(directory, address);
    let place = format!("merge_requests/{}", address.number);
    let request = site.get(&format!("{place}?include_diverged_commits_count=true"))?;
    let pipeline = request.get("head_pipeline").filter(|one| one.is_object());
    // 從 fork 開的 MR，pipeline 在 fork 那個專案裡
    let project = format!("{}/{}", address.host, pipeline.map_or(0, |one| number(one, "project_id")));
    let (parts, problems) = thread::scope(|scope| {
        let approvals = scope.spawn(along(|| site.get(&format!("{place}/approvals"))));
        let asked = scope.spawn(along(|| asked(&site, &address.number.to_string())));
        let closes = scope.spawn(along(|| site.get(&format!("{place}/closes_issues"))));
        let account = scope.spawn(along(|| site.account()));
        let jobs = scope.spawn(along(|| {
            let found = pipeline.map(|one| number(one, "id")).filter(|id| *id > 0);
            found.map_or_else(|| Ok(Jobs::default()), |id| jobs(&Site::named(directory, Forge::GitLab, &project), id))
        }));
        let said = discussions(&site, address.number);
        let mut problems = Vec::new();
        let stopped = || tr("The query failed").to_owned();
        let mut keep = |problem: String| problems.push(problem);
        let parts = Parts {
            discussions: said.map_err(&mut keep).unwrap_or_default(),
            approvals: approvals.join().unwrap_or_else(|_| Err(stopped())).map_err(&mut keep).unwrap_or_default(),
            asked: asked.join().unwrap_or_default(),
            // 舊版或沒開 issue 的專案沒有這一個
            closes: closes.join().ok().and_then(Result::ok).unwrap_or_default(),
            account: account.join().unwrap_or_else(|_| Err(stopped())).map_err(&mut keep).unwrap_or_default(),
            jobs: jobs.join().unwrap_or_else(|_| Err(stopped())).map_err(&mut keep).unwrap_or_default(),
        };
        (parts, problems)
    });
    let found = read(&request, &parts, address).map(|one| Detail { problems, ..one });
    found.ok_or_else(|| tr("Could not understand the answer of glab").to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Parts, read};
    use crate::address::Address;
    use crate::pull::detail::Opinion;
    use crate::pull::gitlab::Reviewer;

    #[test]
    fn who_reviewed_is_put_together_from_three_answers() {
        let request = json!({
            "iid": 7, "title": "t", "description": "b", "state": "opened", "draft": false, "sha": "abc",
            "web_url": "https://git.example.com/g/r/-/merge_requests/7", "author": { "username": "me" },
            "reviewers": [{ "username": "lin" }, { "username": "kai" }], "labels": ["bug"],
            "assignees": [{ "username": "me" }], "milestone": null, "changes_count": "1000+",
            "source_project_id": 1, "target_project_id": 1, "detailed_merge_status": "not_approved",
            "diverged_commits_count": 2, "source_branch": "f", "target_branch": "main",
        });
        let parts = Parts {
            approvals: json!({ "approved_by": [{ "user": { "username": "ana" } }, { "user": { "username": "kai" } }] }),
            asked: vec![Reviewer { name: "lin".into(), state: "requested_changes".into() }],
            account: "me".to_owned(),
            ..Parts::default()
        };
        let address = Address::named("git.example.com/g/r!7").unwrap();
        let found = read(&request, &parts, &address).unwrap();
        let said: Vec<(&str, Opinion, bool)> =
            found.reviewers.iter().map(|one| (one.name.as_str(), one.opinion, one.removable)).collect();
        assert_eq!(
            said,
            [
                ("lin", Opinion::ChangesRequested, true),
                ("kai", Opinion::Approved, true),
                ("ana", Opinion::Approved, false)
            ]
        );
        assert!(found.mine && found.behind && !found.fork && found.milestone.is_empty());
        assert_eq!((found.files, found.facts.len(), found.reference().as_str()), (1000, 1, "!7"));
    }
}
