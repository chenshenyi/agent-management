//! 里程碑的清單與進度，和它底下的 issue 與 MR。

use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use super::{array, ask, number};
use crate::Forge;
use crate::api::Site;
use crate::board::text;

/// 一次最多幾個里程碑
const LIMIT: usize = 30;
/// 一個里程碑底下最多列幾個
const ITEMS: usize = 100;
/// GitLab 的 REST 不給進度，用 GraphQL 一次問完
const PROGRESS: &str = "query($path: ID!, $ids: [ID!]) { project(fullPath: $path) { \
    milestones(ids: $ids) { nodes { id stats { totalIssuesCount closedIssuesCount } } } } }";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Milestone {
    /// 改它的時候指定用的：GitHub 是號碼，GitLab 是全站的 `id`
    pub number: u64,
    pub title: String,
    pub url: String,
    pub open: bool,
    /// `2026-01-31`；沒有是空的
    pub due: String,
    pub description: String,
    /// 關閉的與全部的（GitHub 連 MR 一起算）；網站沒給是 `None`
    pub progress: Option<(u64, u64)>,
}

/// 里程碑底下的一個 issue 或 MR
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub open: bool,
    pub request: bool,
}

fn read(value: &Value, forge: Forge) -> Milestone {
    let [key, url, due] = match forge {
        Forge::GitHub => ["number", "html_url", "due_on"],
        Forge::GitLab => ["id", "web_url", "due_date"],
    };
    let closed = value.get("closed_issues").and_then(Value::as_u64);
    let progress = closed.zip(value.get("open_issues").and_then(Value::as_u64));
    Milestone {
        number: number(value, key),
        title: text(value, "title"),
        url: text(value, url),
        open: ["open", "active"].contains(&text(value, "state").as_str()),
        // GitHub 給的是時間，只留日期
        due: text(value, due).chars().take(10).collect(),
        description: text(value, "description"),
        progress: progress.map(|(done, left)| (done, done.saturating_add(left))),
    }
}

/// 進度填進 GitLab 的里程碑；問不到就不寫
fn progress(site: &Site<'_>, all: &mut [Milestone]) {
    if all.is_empty() {
        return;
    }
    let Ok(project) = site.get("") else {
        return;
    };
    let id = |number: u64| format!("gid://gitlab/Milestone/{number}");
    let ids: Vec<String> = all.iter().map(|one| id(one.number)).collect();
    let asked =
        json!({ "query": PROGRESS, "variables": { "path": text(&project, "path_with_namespace"), "ids": ids } });
    let Ok(found) = site.graphql(&asked) else {
        return;
    };
    let nodes = found.pointer("/data/project/milestones/nodes").and_then(Value::as_array);
    for node in nodes.into_iter().flatten() {
        let count = |name: &str| node.pointer(&format!("/stats/{name}")).and_then(Value::as_u64);
        if let Some(one) = all.iter_mut().find(|one| id(one.number) == text(node, "id")) {
            one.progress = count("closedIssuesCount").zip(count("totalIssuesCount"));
        }
    }
}

/// 開啟中或已關閉的里程碑
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入或連不上。
pub fn list(directory: &Path, forge: Forge, open: bool) -> Result<Vec<Milestone>, String> {
    ask(directory, forge, |site| {
        let endpoint = match (forge, open) {
            (Forge::GitHub, true) => "milestones?state=open&sort=due_on&direction=asc",
            (Forge::GitHub, false) => "milestones?state=closed&sort=due_on&direction=desc",
            (Forge::GitLab, true) => "milestones?state=active",
            (Forge::GitLab, false) => "milestones?state=closed",
        };
        let found = site.get(&format!("{endpoint}&per_page={LIMIT}"))?;
        let mut all: Vec<Milestone> = array(&found)?.iter().map(|one| read(one, forge)).collect();
        if forge == Forge::GitLab {
            progress(site, &mut all);
        }
        Ok(all)
    })
}

/// 一個里程碑
///
/// # Errors
///
/// 沒有這個里程碑，其餘同 [`list`]。
pub fn one(directory: &Path, forge: Forge, which: u64) -> Result<Milestone, String> {
    ask(directory, forge, |site| Ok(read(&site.get(&format!("milestones/{which}"))?, forge)))
}

fn item(value: &Value, forge: Forge, request: bool) -> Item {
    let [key, url] = match forge {
        Forge::GitHub => ["number", "html_url"],
        Forge::GitLab => ["iid", "web_url"],
    };
    Item {
        number: number(value, key),
        title: text(value, "title"),
        url: text(value, url),
        open: ["open", "opened"].contains(&text(value, "state").as_str()),
        request,
    }
}

/// 里程碑底下的 issue，接著 MR
///
/// # Errors
///
/// 同 [`one`]。
pub fn items(directory: &Path, forge: Forge, which: u64) -> Result<Vec<Item>, String> {
    ask(directory, forge, |site| match forge {
        // GitHub 的 issue 清單裡也有 MR
        Forge::GitHub => {
            let found = site.get(&format!("issues?milestone={which}&state=all&per_page={ITEMS}"))?;
            let all = array(&found)?.iter().map(|one| item(one, forge, one.get("pull_request").is_some()));
            let (requests, mut issues): (Vec<Item>, Vec<Item>) = all.partition(|one| one.request);
            issues.extend(requests);
            Ok(issues)
        }
        Forge::GitLab => {
            let some = |what: &str, request: bool| -> Result<Vec<Item>, String> {
                let found = site.get(&format!("milestones/{which}/{what}?per_page={ITEMS}"))?;
                Ok(array(&found)?.iter().map(|one| item(one, forge, request)).collect())
            };
            let mut all = some("issues", false)?;
            all.extend(some("merge_requests", true)?);
            Ok(all)
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::read;
    use crate::Forge;

    #[test]
    fn the_due_date_has_no_time_and_progress_is_of_the_whole() {
        let value = json!({ "number": 2, "title": "1.0", "html_url": "u", "state": "open",
            "due_on": "2027-01-31T08:00:00Z", "open_issues": 4, "closed_issues": 3 });
        let found = read(&value, Forge::GitHub);
        assert_eq!(
            (found.number, found.due.as_str(), found.open, found.progress),
            (2, "2027-01-31", true, Some((3, 7)))
        );
        let bare = read(&json!({ "id": 90, "iid": 1, "state": "closed", "due_date": null }), Forge::GitLab);
        assert_eq!((bare.number, bare.due.as_str(), bare.open, bare.progress), (90, "", false, None));
    }
}
