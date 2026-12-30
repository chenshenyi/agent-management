//! 自架 GitLab 上的 MR：`glab` 是假的，照網址回答，寫的動作連內容記在 `sent`。

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Hub, script};

const GLAB: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
[ "$1" = api ] || { echo "unexpected: $*" >&2; exit 1; }
method=${2#--method=}
typed=no
for one; do case "$one" in "--header=Content-Type: application/json") typed=yes;; api|--*) ;; *) at=$one;; esac; done
name=$(printf %s "$at" | tr '/?&=%' '_____')
echo "$method $at" >> calls
if [ "$method" = GET ] || [ "$at" = graphql ]; then
  [ -e "get-$name" ] || { echo "404 $at" >&2; exit 1; }
  cat "get-$name"
  exit
fi
body=null
case "$*" in *--input=-*) body=$(cat); [ $typed = yes ] || { echo "415 not JSON" >&2; exit 1; };; esac
[ -e "fail-$name" ] && { cat "fail-$name" >&2; exit 1; }
printf '{"method":"%s","at":"%s","body":%s}\n' "$method" "$at" "$body" >> sent
echo "{\"id\":$(wc -l < sent)}""#;

const MR: &str = "projects/g%2Fs%2Fr/merge_requests/7";
const KEY: &str = "git.example.com/g/s/r!7";

/// `glab` 怎麼回答 `at`
fn answer(hub: &Hub, at: &str, value: &Value) {
    let name = at.replace(['/', '?', '&', '=', '%'], "_");
    fs::write(hub.file(&format!("get-{name}")), value.to_string()).unwrap();
}

fn fail(hub: &Hub, at: &str, reason: Option<&str>) {
    let file = hub.file(&format!("fail-{}", at.replace(['/', '%'], "_")));
    match reason {
        Some(reason) => fs::write(file, reason).unwrap(),
        None => fs::remove_file(file).unwrap(),
    }
}

/// 送出去的：方法、位置的最後一段與內容；讀過就清掉
fn sent(hub: &Hub) -> Vec<(String, Value)> {
    let file = hub.file("sent");
    let text = fs::read_to_string(&file).unwrap_or_default();
    drop(fs::remove_file(file));
    let one = |line: &str| {
        let value: Value = serde_json::from_str(line).unwrap();
        let at = value["at"].as_str().unwrap().rsplit("merge_requests/7/").next().unwrap().to_owned();
        (format!("{} {at}", value["method"].as_str().unwrap()), value["body"].clone())
    };
    text.lines().map(one).collect()
}

fn request(head: &str) -> Value {
    json!({ "iid": 7, "title": "Faster", "description": "", "state": "opened", "draft": false, "sha": head,
        "web_url": "https://git.example.com/g/s/r/-/merge_requests/7", "author": { "username": "mei" },
        "source_branch": "theirs", "target_branch": "main", "source_project_id": 1, "target_project_id": 1,
        "diff_refs": { "base_sha": "b", "start_sha": "s", "head_sha": head },
        "reviewers": [], "head_pipeline": { "status": "success" } })
}

/// 別人在自架 GitLab 上的 MR；`me` 是登入的人
fn hub() -> (Hub, String) {
    let hub = Hub::new();
    script(&hub.file("glab"), GLAB);
    hub.git(&["remote", "set-url", "origin", "git@git.example.com:g/s/r.git"]);
    let head = hub.others();
    hub.push_commit(&head, "refs/merge-requests/7/head");
    answer(&hub, "user", &json!({ "username": "me" }));
    answer(&hub, MR, &request(&head));
    answer(&hub, "projects/:id/merge_requests/7", &request(&head));
    let note = |id: u64, who: &str, body: &str| {
        json!({ "id": id, "author": { "username": who }, "body": body, "system": false, "resolvable": true, "resolved": false,
            "position": { "new_path": "a.rs", "old_path": "a.rs", "new_line": 2 } })
    };
    let talk = json!([{ "id": "d", "notes": [note(5, "lin", "Why?"), note(6, "me", "Becuase")] }]);
    answer(&hub, &format!("{MR}/discussions?per_page=100&page=1"), &talk);
    answer(&hub, &format!("{MR}/draft_notes?per_page=100"), &json!([]));
    answer(&hub, &format!("{MR}/approvals"), &json!({ "user_has_approved": false, "approved_by": [] }));
    answer(&hub, &format!("{MR}/reviewers"), &json!([]));
    hub.json(&["config", "set", "gitlab.hosts", "git.example.com"]);
    (hub, head)
}

#[test]
fn a_review_on_gitlab_goes_out_as_one() {
    let (hub, head) = hub();
    let opened = hub.json(&["review", "open", "!7"]);
    assert_eq!((&opened["mr"], &opened["head"]), (&KEY.into(), &head.clone().into()));
    let shown = hub.json(&["review", "show", "7"]);
    assert_eq!((&shown["comments"][0]["path"], &shown["comments"][0]["line"]), (&"a.rs".into(), &2.into()));
    for (file, lines, text, removed) in [
        ("a.rs", "2", "Rename", false),
        ("a.rs", "27-28", "Both", false),
        ("a.rs", "1", "Same", false),
        ("new.rs", "3", "Keep", true),
    ] {
        let extra: &[&str] = if removed { &["--removed"] } else { &[] };
        hub.json(&[&["comment", "add", file, lines, text, "--mr", "7"], extra].concat());
    }
    let card = hub.json(&["review", "submit", "7", "--verdict", "approve", "--body", "Good."])["id"].clone();
    let approve = ["approval", "approve", card.as_str().unwrap()];
    assert_eq!(hub.json(&["approval", "show", approve[2]])["kind"], "gitlab:submit-review");

    // 有自己沒公開的草稿：一起公開會多送
    answer(&hub, &format!("{MR}/draft_notes?per_page=100"), &json!([{ "id": 1 }]));
    assert!(hub.refused(&approve).contains("unpublished draft"));
    answer(&hub, &format!("{MR}/draft_notes?per_page=100"), &json!([]));
    assert_eq!(sent(&hub), []);

    // 不給核准：放上去的草稿都收回，什麼都沒公開
    fail(&hub, &format!("{MR}/approve"), Some("401 Unauthorized"));
    assert!(hub.refused(&approve).contains("401"));
    let taken: Vec<String> = sent(&hub).into_iter().map(|(what, _)| what).collect();
    assert_eq!(taken[..5], vec!["POST draft_notes"; 5]);
    assert!(taken.len() == 10 && taken[5..].iter().all(|one| one.starts_with("DELETE draft_notes/")), "{taken:?}");
    fail(&hub, &format!("{MR}/approve"), None);

    hub.json(&approve);
    let all = sent(&hub);
    let place = |at: usize| {
        let place = &all[at].1["position"];
        (place["old_line"].as_u64(), place["new_line"].as_u64(), place["old_path"].as_str().unwrap_or_default())
    };
    // 改過的行、一段的最後一行、沒改過的行（兩個行號）、改名的檔案刪掉的行
    let expected =
        [(None, Some(2), "a.rs"), (None, Some(28), "a.rs"), (Some(1), Some(1), "a.rs"), (Some(3), None, "old.rs")];
    assert_eq!([0, 1, 2, 3].map(place), expected);
    assert_eq!(all[1].1["note"], "`a.rs:27-28`\n\nBoth");
    assert_eq!(all[4].1, json!({ "note": "Good." }));
    assert_eq!(all[5], ("POST approve".to_owned(), json!({ "sha": head })));
    assert_eq!(all[6], ("POST draft_notes/bulk_publish".to_owned(), json!({ "reviewer_state": "reviewed" })));
    assert_eq!(all.len(), 7);
    let done = hub.json(&["approval", "show", approve[2]]);
    assert_eq!(
        (&done["state"], &done["url"]),
        (&"done".into(), &"https://git.example.com/g/s/r/-/merge_requests/7".into())
    );
}

#[test]
fn requesting_changes_says_when_gitlab_did_not_record_it() {
    let (hub, head) = hub();
    hub.json(&["review", "open", "https://git.example.com/g/s/r/-/merge_requests/7/diffs"]);
    let send = || {
        let card = hub.json(&["review", "submit", "7", "--verdict", "request-changes", "--body", "No"])["id"].clone();
        hub.json(&["approval", "approve", card.as_str().unwrap()]);
        hub.json(&["approval", "show", card.as_str().unwrap()])["note"].as_str().unwrap().to_owned()
    };
    assert!(send().contains("did not record"));
    let state = json!([{ "user": { "username": "me" }, "state": "requested_changes" }]);
    answer(&hub, &format!("{MR}/reviewers"), &state);
    assert_eq!(send(), "Sent");
    sent(&hub);

    // 核可之前又推了一版
    let card = hub.json(&["review", "submit", "7", "--body", "late"])["id"].clone();
    answer(&hub, MR, &request(&head.replace(|_: char| true, "0")));
    assert!(hub.refused(&["approval", "approve", card.as_str().unwrap()]).contains("newer commits"));
    assert_eq!(sent(&hub), []);
}

#[test]
fn an_own_note_is_changed_and_commands_are_not_slipped_in() {
    let (hub, _) = hub();
    hub.json(&["review", "open", "7"]);
    let merge = hub.refused(&["review", "edit-comment", "7", "note:6", "--body", "ok\n/merge"]);
    assert!(merge.contains("as a command"), "{merge}");
    let card = hub.json(&["review", "edit-comment", "7", "note:6", "--body", "Because"])["id"].clone();
    answer(&hub, &format!("{MR}/notes/6"), &json!({ "body": "Becuase" }));
    hub.json(&["approval", "approve", card.as_str().unwrap()]);
    assert_eq!(sent(&hub), [("PUT notes/6".to_owned(), json!({ "body": "Because" }))]);
}

/// 設定了條件的合併：不符合就不送，也不讓 agent 改掉條件
#[test]
fn a_merge_waits_for_the_conditions() {
    let (hub, head) = hub();
    let here = "projects/:id/merge_requests/7";
    answer(&hub, &format!("{here}/approvals"), &json!({ "approved_by": [] }));
    answer(&hub, &format!("{here}/reviewers"), &json!([]));
    hub.done(&["config", "set", "merge.requires", "approval", "checks"]);
    assert!(hub.refused(&["config", "set", "merge.requires", "luck"]).contains("luck"));
    let card = hub.json(&["approval", "add", "gitlab:merge", "--target", "7", "--commit", &head])["id"].clone();
    let refused = hub.refused(&["approval", "approve", card.as_str().unwrap()]);
    assert!(refused.contains("nobody approved it yet") && !refused.contains("checks"), "{refused}");
    // 條件符合就往下走到真的合併；假的 `glab` 不會這個指令
    answer(&hub, &format!("{here}/approvals"), &json!({ "approved_by": [{ "user": { "username": "lin" } }] }));
    assert!(hub.refused(&["approval", "approve", card.as_str().unwrap()]).contains("unexpected: mr merge 7"));
}

/// 請你 review 的：一台主機問一次；GitLab 沒回答時，已經知道的照舊
#[test]
fn review_requests_come_from_the_hosts_of_the_repositories() {
    let (hub, head) = hub();
    hub.json(&["root", "add", hub.work.to_str().unwrap()]);
    let mut asked = request(&head);
    asked["updated_at"] = "2020-01-01T00:00:00Z".into();
    let search = "merge_requests?scope=all&state=opened&reviewer_username=me&per_page=100";
    answer(&hub, search, &json!([asked]));
    hub.json(&["waiting", "--refresh"]);
    let titles = || {
        let all = hub.json(&["waiting"]);
        all.as_array().unwrap().iter().map(|one| one["title"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(titles(), ["!7 Faster"]);
    // GitLab 連不上、GitHub 有回答
    fs::remove_file(hub.file("get-user")).unwrap();
    hub.requested(Some(&[]));
    hub.json(&["waiting", "--refresh"]);
    assert_eq!(titles(), ["!7 Faster"]);
    // 送出 review 就不再列
    answer(&hub, "user", &json!({ "username": "me" }));
    hub.json(&["review", "open", "7"]);
    let card = hub.json(&["review", "submit", "7", "--body", "ok"])["id"].clone();
    hub.json(&["approval", "approve", card.as_str().unwrap()]);
    assert_eq!(titles(), Vec::<String>::new());
}

/// 盯著 MR 的 session 只收到開始之後的新消息；合併了就不再盯
#[test]
fn a_session_hears_what_happened_on_its_mr() {
    let (hub, head) = hub();
    let told = hub.file("told");
    let claude = "case \"$1\" in agents) echo '[]'; exit;; --help|--version) exit;; esac";
    let answered = r#"echo '{"type":"result","is_error":false,"result":"ok"}'"#;
    script(&hub.file("claude"), &format!("#!/bin/sh\n{claude}\ncat >> '{}'\n{answered}\n", told.display()));
    hub.done(&["config", "set", "claude.program", hub.file("claude").to_str().unwrap()]);
    assert!(hub.refused(&["gitlab", "follow", "7"]).contains("no session"));
    let session = hub.json(&["new", "--title", "fixer"])["id"].clone();
    assert_eq!(hub.json(&["gitlab", "follow", "7"])["session"], session);
    let check = || hub.json(&["gitlab", "follow", "--check"])["told"].clone();
    // 本來就有的留言不算新的
    assert_eq!(check(), 0);
    let note = |id: u64, who: &str, body: &str| json!({ "id": id, "author": { "username": who }, "body": body, "resolvable": true, "resolved": false });
    let talk =
        json!([{ "id": "d", "notes": [note(5, "lin", "Why?"), note(8, "me", "Mine"), note(9, "lin", "Still wrong")] }]);
    answer(&hub, &format!("{MR}/discussions?per_page=100&page=1"), &talk);
    let mut failed = request(&head);
    failed["head_pipeline"]["status"] = "failed".into();
    answer(&hub, MR, &failed);
    assert_eq!((check(), check()), (1.into(), 0.into()));
    let wait_for = |expected: &str| {
        let text = || fs::read_to_string(&told).unwrap_or_default();
        assert!(
            (0..200).any(|_| text().contains(expected) || {
                sleep(Duration::from_millis(50));
                false
            }),
            "{}",
            text()
        );
        text()
    };
    let text = wait_for("Still wrong");
    assert!(text.contains(&format!("Checks failed on commit {head}")), "{text}");
    assert!(!text.contains("Why?") && !text.contains("Mine"), "{text}");
    failed["state"] = "merged".into();
    answer(&hub, MR, &failed);
    assert_eq!((check(), check()), (1.into(), 0.into()));
    wait_for("It was merged");
    assert!(hub.refused(&["gitlab", "follow", "--stop"]).contains("not following"));
}

#[test]
fn the_board_lists_what_has_to_be_handled() {
    let (hub, head) = hub();
    let mine = json!({ "iid": 7, "title": "Faster", "state": "opened", "author": { "username": "me" },
        "web_url": "https://git.example.com/g/s/r/-/merge_requests/7", "reviewers": [{ "username": "lin" }],
        "detailed_merge_status": "conflict" });
    let mut asked = mine.clone();
    (asked["iid"], asked["web_url"]) = (8.into(), "u8".into());
    (asked["author"], asked["reviewers"]) = (json!({ "username": "lin" }), json!([{ "username": "me" }]));
    let mut failing = request(&head);
    failing["head_pipeline"] = json!({ "status": "failed" });
    let list = "projects/:id/merge_requests";
    answer(&hub, &format!("{list}?state=opened&order_by=updated_at&per_page=100"), &json!([asked, mine]));
    answer(&hub, "projects/:id/issues?state=opened&per_page=30", &json!([]));
    answer(&hub, "projects/:id", &json!({ "id": 3 }));
    answer(&hub, &format!("{list}/7"), &failing);
    answer(
        &hub,
        &format!("{list}/7/reviewers"),
        &json!([{ "user": { "username": "lin" }, "state": "requested_changes" }]),
    );
    let todo = json!([{ "id": 5, "target": { "iid": 8, "title": "t", "web_url": "u8" } }]);
    answer(&hub, "todos?state=pending&type=MergeRequest&project_id=3&per_page=100", &todo);
    let board = hub.json(&["gitlab", "board"]);
    let found: Vec<_> =
        board["pending"].as_array().unwrap().iter().map(|one| (&one["reference"], &one["reasons"])).collect();
    assert_eq!(
        found,
        [
            (&json!("!8"), &json!(["review-requested", "unread"])),
            (&json!("!7"), &json!(["changes-requested", "checks-failed"]))
        ],
        "{}",
        board["problems"]
    );

    // 新版一次問完：答案一樣，不再逐一問
    let node = |number: &str, name: &str, state: &str, status: &str| {
        let reviewer = json!({ "username": name, "mergeRequestInteraction": { "reviewState": state } });
        json!({ "iid": number, "approvedBy": { "nodes": [] }, "headPipeline": { "status": status },
            "reviewers": { "nodes": [reviewer] } })
    };
    let nodes = [node("8", "me", "UNREVIEWED", "SUCCESS"), node("7", "lin", "REQUESTED_CHANGES", "FAILED")];
    answer(&hub, "graphql", &json!({ "data": { "project": { "mergeRequests": { "nodes": nodes } } } }));
    answer(&hub, "projects/:id", &json!({ "id": 3, "path_with_namespace": "g/s/r" }));
    fs::remove_file(hub.file("calls")).unwrap();
    assert_eq!(hub.json(&["gitlab", "board"])["pending"], board["pending"]);
    let calls = fs::read_to_string(hub.file("calls")).unwrap();
    assert!(calls.contains("POST graphql") && !calls.contains("/reviewers"), "{calls}");
}
