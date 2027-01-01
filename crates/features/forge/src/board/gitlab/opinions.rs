//! 誰對開啟中的 MR 表示過意見：清單上沒有寫，用 GraphQL 一次問完；沒問到的才逐一用 REST 問。

use std::thread;

use serde_json::{Value, json};

use super::super::pending::Reason;
use super::super::{REQUESTS, text};
use super::username;
use crate::api::Site;
use crate::cache::along;
use crate::pull::gitlab::{Reviewer, reviewers};

/// 誰對一個 MR 表示過意見
#[derive(Debug, Default)]
pub struct Opinions {
    /// 有人核准或要求修改了
    pub reviewed: bool,
    /// 使用者自己 review 過了；GitLab 會一直把他留在 reviewer 裡
    pub done: bool,
    /// 有人要求修改、最近一次 pipeline 失敗：清單上的狀態只寫一個不能合併的原因，
    /// 專案沒規定的也不寫，不一定看得出來
    pub troubles: Vec<Reason>,
}

impl Opinions {
    fn new(approved: bool, reviewers: &[Reviewer], failed: bool, account: &str) -> Self {
        let blocked = reviewers.iter().any(Reviewer::blocks);
        let troubles = [(blocked, Reason::ChangesRequested), (failed, Reason::ChecksFailed)];
        Self {
            troubles: troubles.into_iter().filter(|(found, _)| *found).map(|(_, reason)| reason).collect(),
            reviewed: approved || reviewers.iter().any(Reviewer::decided),
            done: reviewers.iter().any(|one| one.name == account && one.done()),
        }
    }
}

/// 一個 MR 的號碼，與問到的
pub type Known = (u64, Opinions);

const QUERY: &str = "query($path: ID!, $count: Int!) { project(fullPath: $path) { \
    mergeRequests(state: opened, sort: UPDATED_DESC, first: $count) { nodes { \
    iid approvedBy(first: 1) { nodes { username } } headPipeline { status } \
    reviewers { nodes { username mergeRequestInteraction { reviewState } } } } } } }";

/// 最近改過的一次問完；舊版沒有這些欄位、或問不到時是空的
pub fn together(site: &Site<'_>, project: &str, account: &str) -> Vec<Known> {
    let body = json!({ "query": QUERY, "variables": { "path": project, "count": REQUESTS } });
    site.graphql(&body).map_or_else(|_unsupported| Vec::new(), |answer| read(&answer, account))
}

fn nodes<'value>(value: &'value Value, path: &str) -> impl Iterator<Item = &'value Value> {
    value.pointer(path).and_then(Value::as_array).into_iter().flatten()
}

/// GraphQL 的狀態是大寫的，其餘與 REST 相同
fn lower(value: &Value, path: &str) -> String {
    value.pointer(path).and_then(Value::as_str).unwrap_or_default().to_lowercase()
}

fn read(answer: &Value, account: &str) -> Vec<Known> {
    let reviewer =
        |one: &Value| Reviewer { name: username(one), state: lower(one, "/mergeRequestInteraction/reviewState") };
    let one = |value: &Value| {
        let approved = nodes(value, "/approvedBy/nodes").next().is_some();
        let all: Vec<Reviewer> = nodes(value, "/reviewers/nodes").map(reviewer).collect();
        let failed = lower(value, "/headPipeline/status") == "failed";
        Some((text(value, "iid").parse().ok()?, Opinions::new(approved, &all, failed, account)))
    };
    nodes(answer, "/data/project/mergeRequests/nodes").filter_map(one).collect()
}

/// 最多逐一問幾個 MR，與同時問幾個
const ASKED: usize = 40;
const AT_ONCE: usize = 8;

/// 逐一問；`wanted` 是號碼與是不是使用者自己的，太多時只問前面的
pub fn separately(site: &Site<'_>, wanted: &[(u64, bool)], account: &str) -> Vec<Known> {
    let mut known = Vec::new();
    for some in wanted.get(..ASKED).unwrap_or(wanted).chunks(AT_ONCE) {
        known.extend(thread::scope(|scope| {
            // 先全部開始，再一個一個等
            let mut asked = Vec::with_capacity(some.len());
            for &(one, mine) in some {
                asked.push((one, scope.spawn(along(move || ask(site, one, account, mine)))));
            }
            asked.into_iter().filter_map(|(one, thread)| Some((one, thread.join().ok()?))).collect::<Vec<_>>()
        }));
    }
    known
}

fn ask(site: &Site<'_>, number: u64, account: &str, mine: bool) -> Opinions {
    let approvals = site.get(&format!("merge_requests/{number}/approvals")).unwrap_or_default();
    let approved = nodes(&approvals, "/approved_by").next().is_some();
    let all = reviewers(site, &number.to_string());
    // 別人的 MR 失敗不必處理，不問
    let whole = if mine { site.get(&format!("merge_requests/{number}")).unwrap_or_default() } else { Value::Null };
    Opinions::new(approved, &all, lower(&whole, "/head_pipeline/status") == "failed", account)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::super::pending::Reason;
    use super::read;

    #[test]
    fn one_answer_tells_about_every_mr() {
        let reviewer =
            |name: &str, state: &str| json!({ "username": name, "mergeRequestInteraction": { "reviewState": state } });
        let one = |number: &str, approved: &[&str], status: &str, reviewers: &[_]| {
            let approved: Vec<_> = approved.iter().map(|name| json!({ "username": name })).collect();
            json!({ "iid": number, "approvedBy": { "nodes": approved }, "headPipeline": { "status": status },
                "reviewers": { "nodes": reviewers } })
        };
        let mut quiet = one("9", &[], "", &[reviewer("me", "UNREVIEWED")]);
        quiet["headPipeline"] = json!(null);
        let all = [
            one("7", &[], "FAILED", &[reviewer("lin", "REQUESTED_CHANGES"), reviewer("me", "REVIEWED")]),
            one("8", &["lin"], "SUCCESS", &[]),
            quiet,
        ];
        let found = read(&json!({ "data": { "project": { "mergeRequests": { "nodes": all } } } }), "me");
        let told: Vec<_> =
            found.iter().map(|(number, said)| (*number, said.reviewed, said.done, said.troubles.as_slice())).collect();
        let troubles = [Reason::ChangesRequested, Reason::ChecksFailed];
        assert_eq!(told, [(7, true, true, &troubles[..]), (8, true, false, &[]), (9, false, false, &[])]);
        // 舊版不認得欄位、看不到專案
        for refused in [json!({ "errors": [{ "message": "no field" }] }), json!({ "data": { "project": null } })] {
            assert!(read(&refused, "me").is_empty(), "{refused}");
        }
    }
}
