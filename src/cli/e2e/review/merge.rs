//! 合併 MR、刪分支，與把合併過的 MR 套到目前分支：`gh`、`glab` 是假的，git 是真的。

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

use super::{Hub, script};

/// 查詢照位置回答（`get-…`），沒準備的是 404；會改東西的記在 `sent`
const GH: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
name() { printf %s "$1" | tr '/?&=%{}' '_______'; }
case "$1 $2" in
"pr view") cat view;;
"pr merge") echo "$*" >> sent;;
"api --method=GET") file="get-$(name "$3")"; [ -e "$file" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }; cat "$file";;
"api --method=DELETE") [ -e refuse ] && { cat refuse >&2; exit 1; }; echo "DELETE $3" >> sent;;
*) echo "unexpected: $*" >&2; exit 1;;
esac"#;

const GLAB: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
name() { printf %s "$1" | tr '/?&=%{}' '_______'; }
method=${2#--method=}
for one; do case "$one" in api|--*) ;; *) at=$one;; esac; done
if [ "$method" = GET ]; then
  [ -e "get-$(name "$at")" ] || { echo "404 $at" >&2; exit 1; }
  cat "get-$(name "$at")"
  exit
fi
printf '%s %s %s\n' "$method" "$at" "$(cat)" >> sent
echo '{"state":"merged","web_url":"https://gitlab.example.com/g/r/-/merge_requests/7"}'"#;

const PULL: &str = "repos/{owner}/{repo}/pulls/7";

pub(super) fn answer(hub: &Hub, at: &str, value: &Value) {
    let name = at.replace(['/', '?', '&', '=', '%', '{', '}'], "_");
    fs::write(hub.file(&format!("get-{name}")), value.to_string()).unwrap();
}

/// 送出去的；讀過就清掉
pub(super) fn sent(hub: &Hub) -> Vec<String> {
    let file = hub.file("sent");
    let text = fs::read_to_string(&file).unwrap_or_default();
    drop(fs::remove_file(file));
    text.lines().map(str::to_owned).collect()
}

pub(super) const HEAD: &str = "0123456789012345678901234567890123456789";

pub(super) fn standing(hub: &Hub, draft: bool, head: &str) {
    let view = json!({ "state": "OPEN", "isDraft": draft, "headRefOid": head, "reviewRequests": [], "latestReviews": [],
        "statusCheckRollup": [] });
    fs::write(hub.file("view"), view.to_string()).unwrap();
}

fn pull(merged: bool, repository: &str) -> Value {
    json!({ "merged": merged, "head": { "ref": "feat/x#1", "repo": { "full_name": repository } },
        "base": { "ref": "main", "repo": { "full_name": "o/r" } } })
}

pub(super) fn propose(hub: &Hub, kind: &str, extra: &[&str]) -> String {
    let card = hub.json(&[&["approval", "add", kind, "--target", "7", "--commit", HEAD], extra].concat());
    card["id"].as_str().unwrap().to_owned()
}

#[test]
fn a_merge_on_github_takes_the_chosen_way_and_only_removes_what_is_safe_to() {
    let hub = Hub::new();
    script(&hub.file("gh"), GH);
    let merged = |extra: &[&str]| {
        let card = propose(&hub, "github:merge", extra);
        hub.json(&["approval", "approve", &card]);
        hub.json(&["approval", "show", &card])
    };

    // 草稿、看過之後又推了：什麼都不送，沒有設條件也一樣
    let card = propose(&hub, "github:merge", &["--merge-method", "squash", "--delete-branch"]);
    standing(&hub, true, HEAD);
    assert!(hub.refused(&["approval", "approve", &card]).contains("draft"));
    standing(&hub, false, &"f".repeat(40));
    assert!(hub.refused(&["approval", "approve", &card]).contains("newer commits"));
    assert_eq!(sent(&hub), Vec::<String>::new());

    standing(&hub, false, HEAD);
    answer(&hub, PULL, &pull(true, "o/r"));
    answer(&hub, "repos/{owner}/{repo}/pulls?state=open&per_page=1&base=feat%2Fx%231", &json!([]));
    answer(&hub, "repos/{owner}/{repo}/git/ref/heads/feat/x%231", &json!({ "object": { "sha": HEAD } }));
    let first = merged(&["--merge-method", "rebase", "--delete-branch"]);
    assert_eq!((&first["state"], &first["note"]), (&"done".into(), &"Merged; the branch feat/x#1 is deleted".into()));
    let merge = format!("pr merge 7 --rebase --match-head-commit={HEAD}");
    let delete = "DELETE repos/{owner}/{repo}/git/refs/heads/feat/x%231".to_owned();
    assert_eq!(sent(&hub), [merge, delete]);

    // 沒說要刪就不刪
    merged(&["--squash"]);
    assert_eq!(sent(&hub), [format!("pr merge 7 --squash --match-head-commit={HEAD}")]);

    let only_merged = |note: &str| {
        let done = merged(&["--delete-branch"]);
        assert_eq!(done["state"], "done", "{done}");
        assert!(done["note"].as_str().unwrap().contains(note), "{note}: {done}");
        let all = sent(&hub);
        assert!(all.len() == 1 && all[0].starts_with("pr merge 7 --merge "), "{note}: {all:?}");
    };
    // 刪不掉：合併已經發生，要說清楚
    fs::write(hub.file("refuse"), "gh: Resource not accessible (HTTP 403)").unwrap();
    only_merged("Merged, but the branch was not deleted: gh: Resource not accessible");
    fs::remove_file(hub.file("refuse")).unwrap();
    answer(&hub, "repos/{owner}/{repo}/git/ref/heads/feat/x%231", &json!({ "object": { "sha": "a" } }));
    only_merged("newer commits");
    answer(&hub, "repos/{owner}/{repo}/pulls?state=open&per_page=1&base=feat%2Fx%231", &json!([{ "number": 8 }]));
    only_merged("Other open MRs merge into feat/x#1");
    answer(&hub, PULL, &pull(true, "someone/r"));
    only_merged("fork");
    answer(&hub, PULL, &pull(false, "o/r"));
    only_merged("merge queue");
}

#[test]
fn a_merge_on_gitlab_says_no_as_clearly_as_yes() {
    let hub = Hub::new();
    script(&hub.file("glab"), GLAB);
    hub.git(&["remote", "set-url", "origin", "git@gitlab.example.com:g/r.git"]);
    let here = "projects/:id/merge_requests/7";
    let request = |squash: bool, remove: bool, source: u64| {
        json!({ "iid": 7, "state": "opened", "draft": false, "sha": HEAD, "squash": squash,
            "force_remove_source_branch": remove, "source_project_id": source, "target_project_id": 1 })
    };
    answer(&hub, &format!("{here}/approvals"), &json!({ "approved_by": [] }));
    answer(&hub, &format!("{here}/reviewers"), &json!([]));
    let approve = |extra: &[&str]| {
        let card = propose(&hub, "gitlab:merge", extra);
        hub.json(&["approval", "approve", &card]);
        let lines = sent(&hub);
        let read = |line: &String| {
            let mut parts = line.splitn(3, ' ');
            let (method, at) = (parts.next().unwrap(), parts.next().unwrap());
            (format!("{method} {at}"), serde_json::from_str::<Value>(parts.next().unwrap()).unwrap())
        };
        lines.iter().map(read).collect::<Vec<_>>()
    };

    answer(&hub, here, &request(true, true, 1));
    let all = approve(&["--merge-method", "merge", "--keep-branch"]);
    assert_eq!(all[0], (format!("PUT {here}"), json!({ "squash": false, "remove_source_branch": false })));
    let kept = json!({ "sha": HEAD, "squash": false, "should_remove_source_branch": false });
    assert_eq!(all[1], (format!("PUT {here}/merge"), kept));

    answer(&hub, here, &request(false, false, 1));
    let squashed = json!({ "sha": HEAD, "squash": true, "should_remove_source_branch": true });
    assert_eq!(approve(&["--squash", "--delete-branch"]), [(format!("PUT {here}/merge"), squashed)]);
    // 什麼都沒選：照 MR 上的設定
    assert_eq!(approve(&[]), [(format!("PUT {here}/merge"), json!({ "sha": HEAD }))]);

    // fork 的分支不刪
    answer(&hub, here, &request(false, false, 2));
    let forked = json!({ "sha": HEAD, "should_remove_source_branch": false });
    assert_eq!(approve(&["--delete-branch"]), [(format!("PUT {here}/merge"), forked)]);

    let refused = hub.refused(&[
        "approval",
        "add",
        "gitlab:merge",
        "--target",
        "7",
        "--commit",
        HEAD,
        "--merge-method",
        "rebase",
    ]);
    assert!(refused.contains("project settings"), "{refused}");
}

/// 網站那一端：另一份 clone，在上面合併完再推回去
struct Site {
    at: PathBuf,
}

impl Site {
    fn git(&self, arguments: &[&str]) -> String {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.at);
        command.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]);
        let done = command.args(arguments).output().unwrap();
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8_lossy(&done.stdout).trim().to_owned()
    }

    /// `main` 之後開一個分支做兩個 commit，`main` 再往前一步。回傳 MR 的 commit（舊的在前）
    fn request(hub: &Hub) -> (Self, Vec<Value>) {
        let at = hub.file("site");
        hub.push("refs/heads/main");
        hub.git(&["clone", "-q", hub.bare.to_str().unwrap(), at.to_str().unwrap()]);
        let site = Self { at };
        site.git(&["checkout", "-q", "-b", "feat"]);
        let mut commits = Vec::new();
        for (name, subject) in [("one.txt", "add one"), ("two.txt", "add two")] {
            fs::write(site.at.join(name), name).unwrap();
            site.git(&["add", "-A"]);
            site.git(&["commit", "-q", "-m", subject, "--date=2026-01-02T03:04:05Z"]);
            commits.push(json!({ "sha": site.git(&["rev-parse", "HEAD"]),
                "commit": { "message": format!("{subject}\n\nbody"), "author": { "date": "2026-01-02T03:04:05Z" } } }));
        }
        site.git(&["checkout", "-q", "main"]);
        fs::write(site.at.join("other.txt"), "other").unwrap();
        site.git(&["add", "-A"]);
        site.git(&["commit", "-q", "-m", "meanwhile"]);
        (site, commits)
    }

    /// 推回去，回傳 `main` 最新的 commit
    fn publish(&self) -> String {
        self.git(&["push", "-q", "origin", "main"]);
        self.git(&["rev-parse", "HEAD"])
    }
}

#[test]
fn a_merged_mr_is_applied_however_github_merged_it() {
    for way in ["merge", "squash", "rebase"] {
        let hub = Hub::new();
        script(&hub.file("gh"), GH);
        let (site, commits) = Site::request(&hub);
        match way {
            "merge" => drop(site.git(&["merge", "-q", "--no-ff", "--no-edit", "feat"])),
            "squash" => {
                site.git(&["merge", "-q", "--squash", "feat"]);
                site.git(&["commit", "-q", "-m", "Both (#7)"]);
            }
            _ => drop(site.git(&["cherry-pick", "main..feat"])),
        }
        let tip = site.publish();
        answer(&hub, PULL, &json!({ "merged": true, "merge_commit_sha": tip, "base": { "ref": "main" } }));
        answer(&hub, &format!("{PULL}/commits?per_page=100"), &Value::Array(commits));
        let there = |names: &[&str]| names.iter().map(|name| hub.work.join(name).exists()).collect::<Vec<_>>();

        // 目前分支沒有那些 commit：抓下來，只套 MR 的改動，不帶目標分支上別人的
        hub.json(&["github", "cherry-pick", "7"]);
        assert_eq!(there(&["one.txt", "two.txt", "other.txt"]), [true, true, false], "{way}");
        let made = hub.git(&["rev-list", "--count", "HEAD"]);
        assert_eq!(made, if way == "rebase" { "3" } else { "2" }, "{way}");
        assert!(hub.refused(&["github", "cherry-pick", "7"]).contains("already"), "{way}");
        assert_eq!(hub.git(&["status", "--porcelain"]), "", "{way}");

        hub.json(&["github", "revert", "#7"]);
        assert_eq!(there(&["one.txt", "two.txt"]), [false, false], "{way}");
    }
}

#[test]
fn a_conflict_waits_and_what_cannot_be_applied_is_refused() {
    let hub = Hub::new();
    script(&hub.file("gh"), GH);
    let (site, commits) = Site::request(&hub);
    site.git(&["merge", "-q", "--no-ff", "--no-edit", "feat"]);
    let tip = site.publish();
    let found = |merged: bool| json!({ "merged": merged, "merge_commit_sha": tip, "base": { "ref": "main" } });
    answer(&hub, &format!("{PULL}/commits?per_page=100"), &Value::Array(commits));
    answer(&hub, PULL, &found(false));
    assert!(hub.refused(&["mr", "revert", "7"]).contains("not merged"));
    answer(&hub, PULL, &found(true));

    fs::write(hub.work.join("a.rs"), "mine\n").unwrap();
    assert!(hub.refused(&["mr", "cherry-pick", "7"]).contains("uncommitted"));
    hub.git(&["checkout", "-q", "a.rs"]);

    hub.save("one.txt", "mine", "my own one");
    let before = hub.git(&["rev-parse", "HEAD"]);
    assert!(hub.refused(&["mr", "cherry-pick", "7"]).contains("conflicts"));
    assert!(hub.refused(&["git", "cherry-pick", "HEAD"]).contains("unfinished"));
    hub.json(&["git", "cherry-pick", "--abort"]);
    assert_eq!((hub.git(&["rev-parse", "HEAD"]), hub.git(&["status", "--porcelain"])), (before, String::new()));

    assert!(hub.refused(&["mr", "cherry-pick", "7"]).contains("conflicts"));
    assert!(hub.refused(&["git", "cherry-pick", "--continue"]).contains("stage"));
    fs::write(hub.work.join("one.txt"), "both").unwrap();
    hub.git(&["add", "one.txt"]);
    hub.json(&["git", "cherry-pick", "--continue"]);
    assert_eq!(fs::read_to_string(hub.work.join("two.txt")).unwrap(), "two.txt");
    assert_eq!(hub.git(&["status", "--porcelain"]), "");
}

#[test]
fn gitlab_names_the_commits_itself() {
    let hub = Hub::new();
    script(&hub.file("glab"), GLAB);
    let (site, commits) = Site::request(&hub);
    // fast-forward：MR 的 commit 本身就在目標分支上
    site.git(&["checkout", "-q", "feat"]);
    site.git(&["rebase", "-q", "main"]);
    let rebased: Vec<String> = site.git(&["rev-list", "--reverse", "main..feat"]).lines().map(str::to_owned).collect();
    assert_eq!((rebased.len(), commits.len()), (2, 2));
    site.git(&["checkout", "-q", "main"]);
    site.git(&["merge", "-q", "--ff-only", "feat"]);
    site.publish();
    // 網址改成 GitLab 的；抓的還是同一個本機 repo
    hub.git(&["remote", "set-url", "origin", "git@gitlab.example.com:g/r.git"]);
    let request =
        json!({ "state": "merged", "target_branch": "main", "merge_commit_sha": null, "squash_commit_sha": null });
    answer(&hub, "projects/:id/merge_requests/7", &request);
    let listed: Vec<Value> = rebased.iter().rev().map(|hash| json!({ "id": hash })).collect();
    answer(&hub, "projects/:id/merge_requests/7/commits?per_page=100", &Value::Array(listed));
    hub.json(&["gitlab", "cherry-pick", "!7"]);
    assert!(hub.work.join("one.txt").exists() && hub.work.join("two.txt").exists());
    assert!(!hub.work.join("other.txt").exists());
}

#[test]
fn a_rebase_is_never_mistaken_for_a_squash() {
    let hub = Hub::new();
    script(&hub.file("gh"), GH);
    let (site, mut commits) = Site::request(&hub);
    site.git(&["cherry-pick", "main..feat"]);
    let tip = site.publish();
    answer(&hub, PULL, &json!({ "merged": true, "merge_commit_sha": tip, "base": { "ref": "main" } }));
    let listed = format!("{PULL}/commits?per_page=100");
    let before = hub.git(&["rev-parse", "HEAD"]);

    // 列不完的：清單的最後一個不是 MR 的最後一個
    let mut many = commits.clone();
    many.resize(100, json!({ "sha": "a", "commit": { "message": "x", "author": { "date": "2026-01-01T00:00:00Z" } } }));
    answer(&hub, &listed, &Value::Array(many));
    assert!(hub.refused(&["mr", "cherry-pick", "7"]).contains("Cannot tell"));
    assert_eq!(hub.git(&["rev-parse", "HEAD"]), before);

    // MR 最後合併過目標分支：rebase 時那個 commit 被丟掉
    commits.push(json!({ "sha": "a", "parents": [{}, {}],
        "commit": { "message": "Merge main into feat", "author": { "date": "2026-01-03T00:00:00Z" } } }));
    answer(&hub, &listed, &Value::Array(commits));
    hub.json(&["mr", "cherry-pick", "7"]);
    assert_eq!(hub.git(&["rev-list", "--count", &format!("{before}..HEAD")]), "2");
}
