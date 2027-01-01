//! 合併前要知道的（repo 允許哪些方式、合併後預設刪不刪分支），與合併過的 MR 在目標分支上變成哪些 commit。唯讀查詢。

use std::path::Path;

use serde_json::Value;

use super::auto::{Waits, waits};
use crate::address::Address;
use crate::api::{Site, encoded};
use crate::board::text;
use crate::{Forge, MrState, github, gitlab};
use am_core::locale::tr;

/// repo 允許的合併方式。GitLab 的 `merge` 是「專案設定的方式，不 squash」
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ways {
    pub merge: bool,
    pub squash: bool,
    pub rebase: bool,
}

/// GitLab 專案設定的合併方式；GitHub 一律是 `Commit`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Commit,
    /// 先 rebase 再做 merge commit
    SemiLinear,
    FastForward,
}

/// 一個 MR 現在合併的話會怎樣
#[expect(clippy::struct_excessive_bools, reason = "網站上各自獨立的設定")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merging {
    pub state: MrState,
    pub title: String,
    /// 分支最新的 commit
    pub head: String,
    pub base: String,
    pub fork: bool,
    pub ways: Ways,
    pub method: Method,
    /// 沒指定時是不是 squash
    pub squash: bool,
    /// 合併後預設刪不刪分支
    pub delete: bool,
    /// 網站自己會刪，取消不了
    pub always_deletes: bool,
    /// 能不能等條件都符合再由網站合併
    pub waits: Waits,
}

fn flag(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

fn at<'value>(value: &'value Value, pointer: &str) -> &'value str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

/// GitHub 的 repo 設定要有寫入權限才看得到；看不到的當作都允許，由網站決定
fn of_github(repository: &Value, pull: &Value) -> Option<Merging> {
    let allowed = |key| flag(repository, key).unwrap_or(true);
    let ways = Ways {
        merge: allowed("allow_merge_commit"),
        squash: allowed("allow_squash_merge"),
        rebase: allowed("allow_rebase_merge"),
    };
    let listed = serde_json::json!({ "state": text(pull, "state").to_uppercase(), "isDraft": pull.get("draft") });
    let state = if flag(pull, "merged") == Some(true) { MrState::Merged } else { github::state(&listed)? };
    let deletes = flag(repository, "delete_branch_on_merge").unwrap_or_default();
    let fork = at(pull, "/head/repo/full_name") != at(pull, "/base/repo/full_name");
    Some(Merging {
        state,
        title: text(pull, "title"),
        head: at(pull, "/head/sha").to_owned(),
        base: at(pull, "/base/ref").to_owned(),
        fork,
        ways,
        method: Method::Commit,
        squash: !ways.merge && ways.squash,
        delete: deletes && !fork,
        always_deletes: deletes && !fork,
        waits: waits(Forge::GitHub, repository, pull),
    })
}

fn of_gitlab(project: &Value, request: &Value) -> Option<Merging> {
    let option = text(project, "squash_option");
    let fork = request.get("source_project_id") != request.get("target_project_id");
    let squash = match option.as_str() {
        "always" => true,
        "never" => false,
        _ => flag(request, "squash").unwrap_or_default(),
    };
    Some(Merging {
        state: gitlab::state(request)?,
        title: text(request, "title"),
        head: text(request, "sha"),
        base: text(request, "target_branch"),
        fork,
        ways: Ways { merge: option != "always", squash: option != "never", rebase: false },
        method: match text(project, "merge_method").as_str() {
            "ff" => Method::FastForward,
            "rebase_merge" => Method::SemiLinear,
            _ => Method::Commit,
        },
        squash,
        // 用 API 開的 MR 可能沒帶這個旗標，那就看專案的
        delete: !fork
            && flag(request, "force_remove_source_branch")
                .or_else(|| flag(project, "remove_source_branch_after_merge"))
                .unwrap_or_default(),
        always_deletes: false,
        waits: waits(Forge::GitLab, project, request),
    })
}

fn puzzled() -> String {
    tr("Could not understand the response of the site").to_owned()
}

fn request_endpoint(forge: Forge, number: u64) -> String {
    match forge {
        Forge::GitHub => format!("pulls/{number}"),
        Forge::GitLab => format!("merge_requests/{number}"),
    }
}

/// 合併 `address` 之前要知道的；`directory` 只是在哪裡執行
///
/// # Errors
///
/// 工具沒安裝、沒登入、沒有這個 MR 或連不上。
pub fn merging(directory: &Path, address: &Address) -> Result<Merging, String> {
    let (forge, name) = (address.forge, address.repository());
    let site = Site::named(directory, forge, &name);
    let repository = site.get("")?;
    let request = site.get(&request_endpoint(forge, address.number))?;
    let found = match forge {
        Forge::GitHub => of_github(&repository, &request),
        Forge::GitLab => of_gitlab(&repository, &request),
    };
    found.ok_or_else(puzzled)
}

/// MR 裡的一個 commit
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
    /// 作者的時間，照網站的寫法（RFC 3339）
    pub authored: String,
}

/// 合併過的 MR 落在目標分支上的樣子
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub merged: bool,
    pub base: String,
    /// 合併時做出來的 commit：GitHub 在 squash、rebase 時是目標分支上最後那一個
    pub merge: String,
    /// GitLab 的 squash
    pub squash: String,
    /// MR 自己的 commit，舊的在前
    pub commits: Vec<Commit>,
    /// commit 太多，沒有全部列出來
    pub more: bool,
}

/// 一次列得出來的 commit 數
const PAGE: usize = 100;

/// 第 `number` 個 MR 合併成什麼
///
/// # Errors
///
/// 同 [`merging`]。
pub fn landed(directory: &Path, forge: Forge, number: u64) -> Result<Landed, String> {
    let site = Site::here(directory, forge);
    let endpoint = request_endpoint(forge, number);
    let request = site.get(&endpoint)?;
    let listed = site.get(&format!("{endpoint}/commits?per_page={PAGE}"))?;
    let listed = listed.as_array().ok_or_else(puzzled)?;
    Ok(read_landed(forge, &request, listed))
}

fn read_landed(forge: Forge, request: &Value, listed: &[Value]) -> Landed {
    let subject = |message: &str| message.lines().next().unwrap_or_default().to_owned();
    // GitHub rebase 合併時丟掉 MR 裡的 merge commit（例如合併過目標分支）
    let dropped = |one: &&Value| {
        forge == Forge::GitHub && one.get("parents").and_then(Value::as_array).is_some_and(|all| all.len() > 1)
    };
    let mut commits: Vec<Commit> = listed
        .iter()
        .filter(|one| !dropped(one))
        .map(|one| match forge {
            Forge::GitHub => Commit {
                hash: text(one, "sha"),
                subject: subject(at(one, "/commit/message")),
                authored: at(one, "/commit/author/date").to_owned(),
            },
            Forge::GitLab => {
                Commit { hash: text(one, "id"), subject: text(one, "title"), authored: text(one, "authored_date") }
            }
        })
        .collect();
    let (merged, base) = match forge {
        Forge::GitHub => (flag(request, "merged") == Some(true), at(request, "/base/ref").to_owned()),
        Forge::GitLab => {
            // GitLab 給的是新的在前
            commits.reverse();
            (text(request, "state") == "merged", text(request, "target_branch"))
        }
    };
    let more = listed.len() >= PAGE;
    Landed {
        merged,
        base,
        merge: text(request, "merge_commit_sha"),
        squash: text(request, "squash_commit_sha"),
        commits,
        more,
    }
}

/// 要合併進 `branch`、已經合併的 MR 的查詢（GitLab）
#[must_use]
pub(crate) fn merged_into(branch: &str, count: usize) -> String {
    format!("merge_requests?state=merged&target_branch={}&order_by=updated_at&per_page={count}", encoded(branch))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Method, Ways, merged_into, of_github, of_gitlab, read_landed};
    use crate::{Forge, MrState};

    #[test]
    fn only_what_the_repo_allows_is_offered() {
        let pull = json!({ "state": "open", "draft": true, "head": { "sha": "a", "repo": { "full_name": "o/r" } },
            "base": { "ref": "main", "repo": { "full_name": "o/r" } } });
        let repository = json!({ "allow_merge_commit": false, "allow_squash_merge": true, "allow_rebase_merge": false,
            "delete_branch_on_merge": true });
        let found = of_github(&repository, &pull).unwrap();
        assert_eq!(found.ways, Ways { merge: false, squash: true, rebase: false });
        assert!(found.squash && found.delete && found.always_deletes && !found.fork);
        assert_eq!(found.state, MrState::Draft);
        // 沒有寫入權限時看不到設定
        let unknown = of_github(&json!({}), &pull).unwrap();
        assert_eq!((unknown.ways.rebase, unknown.delete), (true, false));

        let request = json!({ "state": "opened", "sha": "a", "source_project_id": 1, "target_project_id": 2,
            "force_remove_source_branch": true, "squash": true });
        let project = json!({ "squash_option": "never", "merge_method": "ff" });
        let lab = of_gitlab(&project, &request).unwrap();
        assert_eq!((lab.method, lab.squash, lab.fork, lab.delete), (Method::FastForward, false, true, false));
        assert_eq!(lab.ways, Ways { merge: true, squash: false, rebase: false });
    }

    #[test]
    fn the_commits_of_an_mr_are_listed_oldest_first() {
        let request = json!({ "state": "merged", "target_branch": "main", "merge_commit_sha": null });
        let listed = [json!({ "id": "b", "title": "2" }), json!({ "id": "a", "title": "1" })];
        let found = read_landed(Forge::GitLab, &request, &listed);
        let hashes: Vec<&str> = found.commits.iter().map(|one| one.hash.as_str()).collect();
        assert_eq!((hashes, found.merged, found.merge.as_str()), (vec!["a", "b"], true, ""));
        assert!(merged_into("feat/a&b", 5).contains("target_branch=feat%2Fa%26b&"));
    }
}
