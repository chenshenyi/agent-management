//! GitHub 的一個 pull request。

use std::path::Path;

use serde_json::Value;

use super::{Checks, Pull, Requested, Standing};
use crate::address::Address;
use crate::board::feedback::Comment;
use crate::board::github::{feedback, login, query, rollup};
use crate::board::text;
use crate::github;
use am_core::locale::tr;

const FIELDS: &str = "number,title,body,state,isDraft,url,author,baseRefName,baseRefOid,headRefName,isCrossRepository";

fn parse(json: &str) -> Option<Pull> {
    let value: Value = serde_json::from_str(json).ok()?;
    let url = text(&value, "url");
    Some(Pull {
        address: Address::parse(&url)?,
        url,
        title: text(&value, "title"),
        body: text(&value, "body"),
        author: value.get("author").map_or_default(login),
        state: github::state(&value)?,
        branch: text(&value, "headRefName"),
        fork: value.get("isCrossRepository").and_then(Value::as_bool).unwrap_or_default(),
        base: text(&value, "baseRefName"),
        base_commit: text(&value, "baseRefOid"),
    })
}

fn puzzled() -> String {
    tr("Could not understand the answer of gh").to_owned()
}

pub(super) fn view(directory: &Path, which: &str) -> Result<Pull, String> {
    let found = query(directory, &["pr", "view", "--json", FIELDS, "--", which])?;
    parse(&found).ok_or_else(puzzled)
}

pub(super) fn talk(directory: &Path, address: &Address) -> Result<(Vec<Comment>, bool), String> {
    let (owner, name) = address.path.split_once('/').unwrap_or_default();
    feedback(directory, Some([&address.host, owner, name]), address.number)
}

/// 最多列幾個。預設只給 30 個：被截掉的會看起來像已經處理完
const MOST: &str = "--limit=500";

fn parse_requested(json: &str) -> Option<Vec<Requested>> {
    let listed: Vec<Value> = serde_json::from_str(json).ok()?;
    let read = |one: &Value| {
        let url = text(one, "url");
        Some(Requested {
            address: Address::parse(&url)?,
            url,
            title: text(one, "title"),
            updated: text(one, "updatedAt"),
        })
    };
    Some(listed.iter().filter_map(read).collect())
}

pub fn requested(directory: &Path) -> Result<Vec<Requested>, String> {
    let wanted = ["--review-requested=@me", "--state=open", MOST, "--json=url,title,updatedAt"];
    let found = query(directory, &[["search", "prs"].as_slice(), &wanted].concat())?;
    parse_requested(&found).ok_or_else(puzzled)
}

fn parse_standing(json: &str) -> Option<Standing> {
    let value: Value = serde_json::from_str(json).ok()?;
    let list = |key: &str| value.get(key).and_then(Value::as_array).into_iter().flatten();
    // `latestReviews` 是每個人最後一次的；被作者推新 commit 作廢的是 DISMISSED
    let said = |state: &str| {
        list("latestReviews")
            .filter(|one| text(one, "state") == state)
            .map(|one| one.get("author").map_or_default(login))
            .collect::<Vec<_>>()
    };
    let asked = list("reviewRequests")
        .map(|one| Some(login(one)).filter(|name| !name.is_empty()).unwrap_or_else(|| text(one, "name")));
    let reviewed = list("latestReviews").map(|one| one.get("author").map_or_default(login));
    Some(Standing {
        state: github::state(&value)?,
        head: text(&value, "headRefOid"),
        reviewers: asked.chain(reviewed).filter(|name| !name.is_empty()).collect(),
        approved: said("APPROVED"),
        blocked: said("CHANGES_REQUESTED"),
        checks: rollup(&value).map(|(failed, waiting, _)| match (failed, waiting) {
            (0, 0) => Checks::Passed,
            (0, _) => Checks::Running,
            _ => Checks::Failed,
        }),
    })
}

pub(super) fn standing(directory: &Path, repository: &str, number: &str) -> Result<Standing, String> {
    let wanted = "--json=state,isDraft,headRefOid,reviewRequests,latestReviews,statusCheckRollup";
    let place = format!("--repo={repository}");
    let mut arguments = vec!["pr", "view", wanted];
    arguments.extend((!repository.is_empty()).then_some(place.as_str()));
    arguments.extend(["--", number]);
    parse_standing(&query(directory, &arguments)?).ok_or_else(puzzled)
}

#[cfg(test)]
mod tests {
    use super::{Checks, parse, parse_requested, parse_standing};
    use crate::MrState;

    #[test]
    fn an_answer_that_is_not_a_list_is_not_an_empty_list() {
        let json = r#"[{"url":"https://github.com/o/r/pull/7","title":"t","updatedAt":"2026-12-24T01:02:03Z"}]"#;
        let found = parse_requested(json).unwrap();
        assert_eq!((found[0].address.number, found[0].title.as_str()), (7, "t"));
        assert_eq!(parse_requested("[]").unwrap(), []);
        assert_eq!(parse_requested("{}"), None);
    }

    #[test]
    fn a_pull_request_from_a_fork_is_read() {
        let json = r#"{"number":7,"title":"t","body":"b","state":"OPEN","isDraft":true,"url":"https://github.com/o/r/pull/7",
            "author":{"login":"mei"},"baseRefName":"main","baseRefOid":"abc","headRefName":"main","isCrossRepository":true}"#;
        let one = parse(json).unwrap();
        assert_eq!((one.author.as_str(), one.state, one.fork), ("mei", MrState::Draft, true));
        assert_eq!((one.base.as_str(), one.branch.as_str()), ("main", "main"));
        assert_eq!(parse("{}"), None);
    }

    #[test]
    fn a_dismissed_approval_no_longer_counts() {
        let json = r#"{"state":"OPEN","isDraft":false,"headRefOid":"abc","reviewRequests":[{"login":"lin"},{"name":"core"}],
            "latestReviews":[{"author":{"login":"mei"},"state":"APPROVED"},{"author":{"login":"kai"},"state":"DISMISSED"}],
            "statusCheckRollup":[{"conclusion":"SUCCESS"},{"state":"PENDING"}]}"#;
        let found = parse_standing(json).unwrap();
        assert_eq!(found.reviewers, ["lin", "core", "mei", "kai"]);
        assert_eq!((found.approved.len(), found.blocked.len(), found.checks), (1, 0, Some(Checks::Running)));
    }
}
