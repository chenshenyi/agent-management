//! GitLab 的一個 merge request：走 `glab api`。

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::{Checks, Pull, Requested, Standing};
use crate::address::Address;
use crate::api::Site;
use crate::board::feedback::Comment;
use crate::board::gitlab::{comments, username};
use crate::board::text;
use crate::{Forge, gitlab, run};
use am_core::locale::tr;

/// 一次最多拿幾個；GitLab 一頁的上限
const PAGE: usize = 100;

fn parse(value: &Value) -> Option<Pull> {
    let url = text(value, "web_url");
    let project = |key: &str| value.get(key).and_then(Value::as_u64);
    Some(Pull {
        address: Address::parse(&url)?,
        url,
        title: text(value, "title"),
        body: text(value, "description"),
        author: value.get("author").map_or_default(username),
        state: gitlab::state(value)?,
        branch: text(value, "source_branch"),
        fork: project("source_project_id") != project("target_project_id"),
        base: text(value, "target_branch"),
        base_commit: value.get("diff_refs").map_or_default(|refs| text(refs, "start_sha")),
    })
}

fn puzzled() -> String {
    tr("Could not understand the answer of glab").to_owned()
}

pub(super) fn view(directory: &Path, which: &str) -> Result<Pull, String> {
    let address = Address::parse(which);
    let site = address.as_ref().map_or_else(|| Site::here(directory, Forge::GitLab), |one| Site::of(directory, one));
    let number = match &address {
        Some(one) => one.number,
        None => match which.parse() {
            Ok(number) => number,
            Err(_branch) => {
                let latest = run(gitlab::command(directory, which)).map(|json| gitlab::parse(&json))?;
                latest.ok_or_else(|| tr("This branch has no MR").to_owned())?.number
            }
        },
    };
    parse(&site.get(&format!("merge_requests/{number}"))?).ok_or_else(puzzled)
}

/// 每個 MR 的討論最多拿幾頁
const PAGES: usize = 5;

/// 全部的討論；太多時只有前面幾頁
pub fn discussions(site: &Site<'_>, number: u64) -> Result<Vec<Value>, String> {
    let mut found = Vec::new();
    for page in 1..=PAGES {
        let one = site.get(&format!("merge_requests/{number}/discussions?per_page={PAGE}&page={page}"))?;
        let all = one.as_array().cloned().ok_or_else(puzzled)?;
        let last = all.len() < PAGE;
        found.extend(all);
        if last {
            break;
        }
    }
    Ok(found)
}

pub(super) fn talk(directory: &Path, pull: &Pull) -> Result<(Vec<Comment>, bool), String> {
    let site = Site::of(directory, &pull.address);
    let account = site.account()?;
    let all = discussions(&site, pull.address.number)?;
    Ok((comments(&all, &pull.url, &account), pull.author == account))
}

/// 一個 reviewer 與他做到哪裡（`unreviewed`、`reviewed`、`requested_changes`、`approved`…）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reviewer {
    pub name: String,
    pub state: String,
}

impl Reviewer {
    /// 做過 review 了：GitLab 會一直把他留在 reviewer 裡
    #[must_use]
    pub fn done(&self) -> bool {
        self.state == "reviewed" || self.decided()
    }

    /// 核准或要求修改了
    #[must_use]
    pub fn decided(&self) -> bool {
        self.state == "approved" || self.blocks()
    }

    #[must_use]
    pub fn blocks(&self) -> bool {
        self.state == "requested_changes"
    }
}

/// 請了誰 review；舊版沒有這一個，問不到也當成沒有
#[must_use]
pub fn reviewers(site: &Site<'_>, number: &str) -> Vec<Reviewer> {
    read_reviewers(&site.get(&format!("merge_requests/{number}/reviewers")).unwrap_or_default())
}

fn read_reviewers(value: &Value) -> Vec<Reviewer> {
    let read = |one: &Value| Reviewer { name: one.get("user").map_or_default(username), state: text(one, "state") };
    value.as_array().into_iter().flatten().map(read).collect()
}

fn parse_requested(value: &Value) -> Option<Requested> {
    let url = text(value, "web_url");
    let title = text(value, "title");
    Some(Requested { address: Address::parse(&url)?, url, title, updated: text(value, "updated_at") })
}

pub fn requested(directory: &Path, host: &str) -> Result<Vec<Requested>, String> {
    let site = Site::on(directory, Forge::GitLab, host);
    let account = site.account()?;
    let all =
        site.global(&format!("merge_requests?scope=all&state=opened&reviewer_username={account}&per_page={PAGE}"))?;
    let mut found: Vec<Requested> = all.as_array().ok_or_else(puzzled)?.iter().filter_map(parse_requested).collect();
    found.retain(|one| {
        let asked = reviewers(&Site::of(directory, &one.address), &one.address.number.to_string());
        !asked.iter().any(|reviewer| reviewer.name == account && reviewer.done())
    });
    Ok(found)
}

pub(super) fn standing(directory: &Path, repository: &str, number: &str) -> Result<Standing, String> {
    let site = Site::named(directory, Forge::GitLab, repository);
    let one = format!("merge_requests/{number}");
    let value = site.get(&one)?;
    let approvals = site.get(&format!("{one}/approvals"))?;
    build(&value, &approvals, &reviewers(&site, number)).ok_or_else(puzzled)
}

fn build(value: &Value, approvals: &Value, reviewers: &[Reviewer]) -> Option<Standing> {
    let users = |from: &Value| from.get("user").map_or_default(username);
    let approved: Vec<String> =
        approvals.get("approved_by").and_then(Value::as_array).into_iter().flatten().map(users).collect();
    let blocked = reviewers.iter().filter(|one| one.blocks());
    let asked = value.get("reviewers").and_then(Value::as_array).into_iter().flatten().map(username);
    let everyone: BTreeSet<String> = asked.chain(approved.iter().cloned()).collect();
    let pipeline = value.get("head_pipeline").map_or_default(|one| text(one, "status"));
    Some(Standing {
        state: gitlab::state(value)?,
        head: text(value, "sha"),
        reviewers: everyone.into_iter().collect(),
        blocked: blocked.map(|one| one.name.clone()).collect(),
        approved,
        checks: match pipeline.as_str() {
            "" | "skipped" => None,
            "success" => Some(Checks::Passed),
            "failed" | "canceled" => Some(Checks::Failed),
            _ => Some(Checks::Running),
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Checks, build, parse, read_reviewers};
    use crate::MrState;

    #[test]
    fn a_merge_request_in_a_nested_group_is_read() {
        let one = parse(&json!({
            "iid": 7, "title": "t", "description": "b", "state": "opened", "draft": false,
            "web_url": "https://git.example.com/g/s/r/-/merge_requests/7", "author": { "username": "mei" },
            "source_branch": "faster", "target_branch": "main", "source_project_id": 2, "target_project_id": 1,
            "diff_refs": { "base_sha": "a", "start_sha": "b", "head_sha": "c" },
        }))
        .unwrap();
        assert_eq!(one.address.to_string(), "git.example.com/g/s/r!7");
        assert_eq!((one.author.as_str(), one.fork, one.base_commit.as_str()), ("mei", true, "b"));
    }

    #[test]
    fn who_approved_comes_from_the_approvals_and_not_from_the_merge_status() {
        let value = json!({ "state": "opened", "sha": "abc", "detailed_merge_status": "mergeable",
            "reviewers": [{ "username": "lin" }], "head_pipeline": null });
        let found = build(&value, &json!({ "approved": true, "approved_by": [] }), &[]).unwrap();
        assert_eq!((found.state, found.approved.len(), found.checks), (MrState::Open, 0, None));
        let approvals = json!({ "approved_by": [{ "user": { "username": "mei" } }] });
        let states = json!([{ "user": { "username": "lin" }, "state": "requested_changes" }]);
        let mut running = value;
        running["head_pipeline"] = json!({ "status": "manual" });
        let blocked = build(&running, &approvals, &read_reviewers(&states)).unwrap();
        assert_eq!(
            (blocked.reviewers, blocked.blocked),
            (vec!["lin".to_owned(), "mei".to_owned()], vec!["lin".to_owned()])
        );
        assert_eq!(blocked.checks, Some(Checks::Running));
    }
}
