//! 條件都符合之後由網站自己合併（GitHub 的 auto-merge、GitLab 的 merge when checks pass）：現在能不能設定，與 GitHub 的設定、兩家的取消。
//!
//! GitHub 不用 `gh pr merge --auto`：必要的檢查都過了、別的還在跑或失敗時，它會當場合併。
//! 直接打設定的 API，沒有東西要等時網站會拒絕，不會變成合併。

use serde_json::{Value, json};

use crate::api::Site;
use crate::board::text;
use crate::runs::Status;
use crate::{Forge, NO_ANSWER};
use am_core::locale::tr;

/// 現在設定「之後自動合併」會怎樣
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waits {
    /// 已經設定了
    Set,
    /// 還有東西要等，可以設定
    Offered,
    /// 網站認為沒有東西要等（或還沒算好）。`unfinished` 是有檢查沒過，但 repo 沒有規定一定要過
    Nothing { unfinished: bool },
    /// repo 沒有開放
    Off,
}

/// `request` 是 REST 給的那個 MR；`repository` 沒問的給 `Null`。看不到的設定當作開放，由網站決定
#[must_use]
pub fn waits(forge: Forge, repository: &Value, request: &Value) -> Waits {
    match forge {
        Forge::GitHub if request.get("auto_merge").is_some_and(Value::is_object) => Waits::Set,
        Forge::GitHub => match text(request, "mergeable_state").as_str() {
            "clean" | "has_hooks" => Waits::Nothing { unfinished: false },
            "unstable" => Waits::Nothing { unfinished: true },
            _ if repository.get("allow_auto_merge").and_then(Value::as_bool) == Some(false) => Waits::Off,
            _ => Waits::Offered,
        },
        Forge::GitLab if set_on_gitlab(request) => Waits::Set,
        Forge::GitLab => {
            let running = request.get("head_pipeline").is_some_and(|one| Status::of(&text(one, "status")).active());
            let settled = ["mergeable", "checking", "unchecked", "preparing", "approvals_syncing", ""];
            // pipeline 沒在跑又可以合併時，GitLab 收到「之後再合併」會當場合併
            if !running && settled.contains(&text(request, "detailed_merge_status").as_str()) {
                Waits::Nothing { unfinished: false }
            } else {
                Waits::Offered
            }
        }
    }
}

pub(crate) fn set_on_gitlab(request: &Value) -> bool {
    request.get("merge_when_pipeline_succeeds").and_then(Value::as_bool).unwrap_or_default()
}

fn request_of(forge: Forge, number: &str) -> String {
    match forge {
        Forge::GitHub => format!("pulls/{number}"),
        Forge::GitLab => format!("merge_requests/{number}"),
    }
}

/// GraphQL 的動作與它收的型別
const ENABLE: [&str; 2] = ["enablePullRequestAutoMerge", "EnablePullRequestAutoMergeInput"];
const DISABLE: [&str; 2] = ["disablePullRequestAutoMerge", "DisablePullRequestAutoMergeInput"];

/// 在 GitHub 上改一個 pull request 的自動合併；回傳改完之後設定著沒有，與它是不是已經合併
fn change(
    site: &Site<'_>,
    pull: &Value,
    [name, kind]: [&str; 2],
    more: &[(&str, &str)],
) -> Result<(bool, bool), String> {
    let mut input = json!({ "pullRequestId": text(pull, "node_id") });
    if let Some(fields) = input.as_object_mut() {
        fields.extend(more.iter().map(|(key, value)| ((*key).to_owned(), (*value).into())));
    }
    let asked = format!(
        "mutation($input:{kind}!){{{name}(input:$input){{pullRequest{{state autoMergeRequest{{enabledAt}}}}}}}}"
    );
    let found = site.write("POST", "graphql", Some(&json!({ "query": asked, "variables": { "input": input } })))?;
    let now = found.pointer(&format!("/data/{name}/pullRequest")).filter(|one| one.is_object());
    let now = now.ok_or_else(|| NO_ANSWER.tr().to_owned())?;
    Ok((now.get("autoMergeRequest").is_some_and(Value::is_object), text(now, "state") == "MERGED"))
}

/// 設定好之後的樣子
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    Set,
    Merged,
    /// 網站收下了，但還看不出結果（例如排進 merge queue）
    Accepted,
}

/// 設定 GitHub 的 auto-merge：只在分支還停在 `commit` 時。`pull` 是 REST 給的那個 pull request，`way` 是 `merge`、`squash`、`rebase`
///
/// # Errors
///
/// 沒有東西要等、repo 沒開放、分支有新的 commit、沒有權限或連不上；太久沒有回應不代表沒送出去。
pub fn on_github(site: &Site<'_>, pull: &Value, way: &str, commit: &str) -> Result<Done, String> {
    let way = way.to_uppercase();
    let more = [("mergeMethod", way.as_str()), ("expectedHeadOid", commit)];
    Ok(match change(site, pull, ENABLE, &more)? {
        (_, true) => Done::Merged,
        (true, false) => Done::Set,
        (false, false) => Done::Accepted,
    })
}

/// 取消自動合併；MR 留著
///
/// # Errors
///
/// 本來就沒有設定、已經合併、沒有權限或連不上。
pub fn cancel(site: &Site<'_>, forge: Forge, number: &str) -> Result<(), String> {
    match forge {
        Forge::GitHub => {
            let pull = site.get(&request_of(forge, number))?;
            match change(site, &pull, DISABLE, &[])? {
                (false, _) => Ok(()),
                (true, _) => Err(NO_ANSWER.tr().to_owned()),
            }
        }
        // 新的 `cancel_auto_merge` 19.5 才有；這個每一版都有，但取消不了時照樣回 201，要看內容
        Forge::GitLab => {
            let endpoint = format!("{}/cancel_merge_when_pipeline_succeeds", request_of(forge, number));
            let answer = site.send("POST", &endpoint, None)?;
            if text(&answer, "status") != "error" {
                return Ok(());
            }
            let said = text(&answer, "message");
            Err(if said.is_empty() { tr("This MR is not set to merge by itself").to_owned() } else { said })
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Waits, waits};
    use crate::Forge;

    const NOTHING: Waits = Waits::Nothing { unfinished: false };

    #[test]
    fn github_has_something_to_wait_for_only_while_the_repo_holds_the_merge() {
        let found = |state: &str, repository: &Value| {
            waits(Forge::GitHub, repository, &json!({ "mergeable_state": state, "auto_merge": null }))
        };
        let (open, off) = (json!({ "allow_auto_merge": true }), json!({ "allow_auto_merge": false }));
        assert_eq!((found("blocked", &open), found("blocked", &off)), (Waits::Offered, Waits::Off));
        assert_eq!((found("clean", &open), found("has_hooks", &off)), (NOTHING, NOTHING));
        // 還有檢查在跑，但 repo 沒有規定要過：這時候設定等於當場合併
        assert_eq!(found("unstable", &open), Waits::Nothing { unfinished: true });
        // 看不到設定（沒有寫入權限）或還沒算好：由網站決定
        assert_eq!((found("blocked", &Value::Null), found("unknown", &open)), (Waits::Offered, Waits::Offered));
        let set = json!({ "mergeable_state": "blocked", "auto_merge": { "merge_method": "squash" } });
        assert_eq!(waits(Forge::GitHub, &off, &set), Waits::Set);
    }

    #[test]
    fn gitlab_would_merge_at_once_when_nothing_is_running() {
        let found = |pipeline: Value, status: &str| {
            let request = json!({ "head_pipeline": pipeline, "detailed_merge_status": status });
            waits(Forge::GitLab, &Value::Null, &request)
        };
        let pipeline = |status: &str| json!({ "status": status });
        // 沒有規定 pipeline 要過時，跑著也說可以合併
        assert_eq!(found(pipeline("running"), "mergeable"), Waits::Offered);
        for done in [pipeline("success"), pipeline("failed"), Value::Null] {
            assert_eq!(found(done.clone(), "mergeable"), NOTHING);
            assert_eq!(found(done.clone(), "checking"), NOTHING, "it may turn out to be mergeable");
            assert_eq!(found(done, "not_approved"), Waits::Offered);
        }
        let set = json!({ "merge_when_pipeline_succeeds": true, "detailed_merge_status": "mergeable" });
        assert_eq!(waits(Forge::GitLab, &Value::Null, &set), Waits::Set);
    }
}
