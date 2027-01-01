//! 條件都符合之後由網站合併：`gh`、`glab` 是假的。最要緊的是「之後」不會變成當場合併。

use std::fs;

use serde_json::{Value, json};

use super::merge::{HEAD, answer, propose, sent, standing};
use super::{Hub, script};

/// 查詢照位置回答，會改東西的（`POST graphql`、合併）記在 `sent`，回答寫在 `reply`
const GH: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
name() { printf %s "$1" | tr '/?&=%{}' '_______'; }
case "$1 $2" in
"pr view") cat view;;
"api --method=GET") cat "get-$(name "$3")";;
"api --method=POST") cat >> sent; echo >> sent; [ -e refuse ] && { cat refuse >&2; exit 1; }; cat reply;;
*) echo "$*" >> sent;;
esac"#;

const GLAB: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
name() { printf %s "$1" | tr '/?&=%{}' '_______'; }
for one; do case "$one" in api|--*) ;; *) at=$one;; esac; done
if [ "$2" = --method=GET ]; then cat "get-$(name "$at")"; exit; fi
case "$*" in *--input=-*) body=$(cat);; *) body=null;; esac
printf '%s %s %s\n' "${2#--method=}" "$at" "$body" >> sent
cat reply"#;

fn reply(hub: &Hub, value: &Value) {
    fs::write(hub.file("reply"), value.to_string()).unwrap();
}

fn waiting_on_github(hub: &Hub, state: &str) {
    let pull = json!({ "node_id": "PR_7", "mergeable_state": state, "auto_merge": null });
    answer(hub, "repos/{owner}/{repo}/pulls/7", &pull);
}

fn note(hub: &Hub, card: &str) -> String {
    hub.json(&["approval", "approve", card]);
    let done = hub.json(&["approval", "show", card]);
    assert_eq!(done["state"], "done", "{done}");
    done["note"].as_str().unwrap().to_owned()
}

#[test]
fn github_is_asked_to_merge_later_and_never_to_merge_now() {
    let hub = Hub::new();
    script(&hub.file("gh"), GH);
    let card = propose(&hub, "github:auto-merge", &["--merge-method", "squash"]);

    // 跟合併一樣的關卡：草稿、看過之後又推了
    standing(&hub, true, HEAD);
    assert!(hub.refused(&["approval", "approve", &card]).contains("draft"));
    standing(&hub, false, &"f".repeat(40));
    assert!(hub.refused(&["approval", "approve", &card]).contains("newer commits"));
    standing(&hub, false, HEAD);
    // 沒有東西要等：不送，也不改成合併
    for state in ["clean", "unstable", "has_hooks"] {
        waiting_on_github(&hub, state);
        assert!(hub.refused(&["approval", "approve", &card]).contains("nothing to wait for"), "{state}");
    }
    assert_eq!(sent(&hub), Vec::<String>::new());

    // 網站不肯：說原因，不換別的方法
    waiting_on_github(&hub, "blocked");
    fs::write(hub.file("refuse"), "gh: Auto merge is not allowed for this repository").unwrap();
    assert!(hub.refused(&["approval", "approve", &card]).contains("Auto merge is not allowed"));
    assert_eq!(sent(&hub).len(), 1);
    fs::remove_file(hub.file("refuse")).unwrap();

    let request = |state: &str, set: bool| json!({ "state": state, "autoMergeRequest": set.then(|| json!({})) });
    let replied = |name: &str, state: &str, set: bool| {
        reply(&hub, &json!({ "data": { name: { "pullRequest": request(state, set) } } }));
    };
    replied("enablePullRequestAutoMerge", "OPEN", true);
    assert_eq!(note(&hub, &card), "The website merges it once everything it waits for has passed");
    let all = sent(&hub);
    let asked: Value = serde_json::from_str(&all[0]).unwrap();
    let input = json!({ "pullRequestId": "PR_7", "mergeMethod": "SQUASH", "expectedHeadOid": HEAD });
    assert_eq!((all.len(), &asked["variables"]["input"]), (1, &input));
    assert!(asked["query"].as_str().unwrap().starts_with("mutation($input:EnablePullRequestAutoMergeInput!)"));

    let off = hub.json(&["approval", "add", "github:auto-merge-off", "--target", "7"]);
    replied("disablePullRequestAutoMerge", "OPEN", false);
    assert_eq!(note(&hub, off["id"].as_str().unwrap()), "It no longer merges by itself");
    assert!(sent(&hub)[0].contains("DisablePullRequestAutoMergeInput"));

    // GitHub 之後才合併，刪分支由 repo 決定：不收下再默默不做
    let add = ["approval", "add", "github:auto-merge", "--target", "7", "--commit", HEAD, "--delete-branch"];
    assert!(hub.refused(&add).contains("--delete-branch"));
}

#[test]
fn a_condition_the_website_does_not_know_still_holds_back_merging_later() {
    let hub = Hub::new();
    script(&hub.file("gh"), GH);
    hub.done(&["config", "set", "merge.requires", "approval", "checks"]);
    let view = |reviews: Value, checks: Value| {
        let value = json!({ "state": "OPEN", "isDraft": false, "headRefOid": HEAD, "reviewRequests": [],
            "latestReviews": reviews, "statusCheckRollup": checks });
        fs::write(hub.file("view"), value.to_string()).unwrap();
    };
    let approved = json!([{ "author": { "login": "mei" }, "state": "APPROVED" }]);
    let (running, failed) = (json!([{ "state": "PENDING" }]), json!([{ "state": "FAILURE" }]));
    let card = propose(&hub, "github:auto-merge", &[]);
    view(json!([]), running.clone());
    let refused = hub.refused(&["approval", "approve", &card]);
    assert!(refused.contains("nobody approved it yet") && !refused.contains("running"), "{refused}");
    view(approved.clone(), failed);
    assert!(hub.refused(&["approval", "approve", &card]).contains("its checks failed"));
    view(approved, running);
    waiting_on_github(&hub, "blocked");
    let set = json!({ "state": "OPEN", "autoMergeRequest": {} });
    reply(&hub, &json!({ "data": { "enablePullRequestAutoMerge": { "pullRequest": set } } }));
    assert!(note(&hub, &card).contains("once everything"));
}

#[test]
fn gitlab_gets_both_names_so_an_old_one_does_not_merge_at_once() {
    let hub = Hub::new();
    script(&hub.file("glab"), GLAB);
    hub.git(&["remote", "set-url", "origin", "git@gitlab.example.com:g/r.git"]);
    let here = "projects/:id/merge_requests/7";
    let request = |pipeline: &str| {
        answer(
            &hub,
            here,
            &json!({ "iid": 7, "state": "opened", "draft": false, "sha": HEAD, "squash": false,
            "source_project_id": 1, "target_project_id": 1, "detailed_merge_status": "mergeable",
            "head_pipeline": { "status": pipeline } }),
        );
    };
    answer(&hub, &format!("{here}/approvals"), &json!({ "approved_by": [] }));
    answer(&hub, &format!("{here}/reviewers"), &json!([]));
    let card = propose(&hub, "gitlab:auto-merge", &["--squash", "--delete-branch"]);
    request("success");
    assert!(hub.refused(&["approval", "approve", &card]).contains("nothing to wait for"));
    assert_eq!(sent(&hub), Vec::<String>::new());

    request("running");
    reply(&hub, &json!({ "state": "opened", "merge_when_pipeline_succeeds": true, "web_url": "https://x/7" }));
    assert_eq!(note(&hub, &card), "The website merges it once everything it waits for has passed");
    let all = sent(&hub);
    let body: Value = serde_json::from_str(all[0].strip_prefix(&format!("PUT {here}/merge ")).unwrap()).unwrap();
    let wanted = json!({ "sha": HEAD, "squash": true, "should_remove_source_branch": true,
        "auto_merge": true, "merge_when_pipeline_succeeds": true });
    assert_eq!((all.len(), body), (1, wanted));

    // pipeline 剛好在這時候過了：已經合併就說合併了
    let late = propose(&hub, "gitlab:auto-merge", &[]);
    reply(&hub, &json!({ "state": "merged", "merge_when_pipeline_succeeds": true, "web_url": "https://x/7" }));
    assert_eq!(note(&hub, &late), "Merged");
    sent(&hub);

    // 取消不了時 GitLab 照樣回 201
    let off = hub.json(&["approval", "add", "gitlab:auto-merge-off", "--target", "7"]);
    let off = off["id"].as_str().unwrap();
    reply(&hub, &json!({ "status": "error", "message": "Can't cancel the automatic merge", "http_status": 406 }));
    assert!(hub.refused(&["approval", "approve", off]).contains("Can't cancel"));
    reply(&hub, &json!({ "status": "success" }));
    assert_eq!(note(&hub, off), "It no longer merges by itself");
    assert_eq!(sent(&hub).pop().unwrap(), format!("POST {here}/cancel_merge_when_pipeline_succeeds null"));
}
