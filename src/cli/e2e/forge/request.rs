//! 一個 MR 的命令：`gh`、`glab` 是假的。只提出核可卡片，核可了才送，而且送到那個 MR 所在的 repo。

use serde_json::{Value, json};

use super::tracker::Site;

const HEAD: &str = "0123456789012345678901234567890123456789";

fn pull() -> Value {
    json!({ "number": 7, "title": "t", "body": "old", "state": "OPEN", "isDraft": false,
        "url": "https://github.com/o/r/pull/7", "author": { "login": "mei" }, "baseRefName": "main",
        "baseRefOid": "abc", "headRefName": "f", "headRefOid": HEAD, "isCrossRepository": false,
        "statusCheckRollup": [], "latestReviews": [], "reviewRequests": [] })
}

fn github() -> Site {
    let site = Site::new("git@github.com:fork/r.git");
    site.answer("pr", &pull());
    let mut request = pull();
    request["reviewThreads"] = json!({ "nodes": [{ "id": "PRRT_a", "isResolved": false, "path": "a.rs", "line": 3,
        "comments": { "nodes": [{ "databaseId": 5, "author": { "login": "lin" }, "body": "why" }] } }] });
    site.answer("graphql", &json!({ "data": { "repository": { "pullRequest": request } } }));
    site.answer("get-repos_o_r_pulls_7", &json!({ "body": "old", "state": "open", "head": { "sha": HEAD } }));
    site
}

#[test]
fn what_is_done_to_a_pull_request_goes_to_the_repo_it_is_in() {
    let site = github();
    let found = site.json(&["mr", "view", "#7"]);
    assert_eq!((&found["address"], &found["talks"][0]["thread"]), (&json!("github.com/o/r#7"), &json!("PRRT_a")));
    assert!(site.refused(&["ui", "mr", "7"]).contains("The window is not open"), "found, and nobody to show it");
    let sent = |arguments: &[&str]| site.approved(&[&["mr"], arguments].concat());
    assert_eq!(
        sent(&["comment", "7", "--body", "hi"]),
        ["pr comment 7 --body-file=- --repo=github.com/o/r <hi>"],
        "the folder is a fork of the repo the MR is in"
    );
    assert_eq!(sent(&["close", "7"]), ["pr close 7 --repo=github.com/o/r <>"]);
    assert_eq!(sent(&["reopen", "7"]), ["pr reopen 7 --repo=github.com/o/r <>"]);
    let edited =
        sent(&["edit", "7", "--title", "T", "--body", "new", "--ready", "--add-reviewer", "lin", "--add-label", "bug"]);
    assert_eq!(
        edited,
        [
            "pr edit 7 --add-label=bug --add-reviewer=lin --title=T --body-file=- --repo=github.com/o/r <new>",
            "pr ready 7 --repo=github.com/o/r <>"
        ]
    );
    let replied = sent(&["reply", "7", "PRRT_a", "--body", "done"]);
    assert!(replied[0].contains("--hostname=github.com repos/o/r/pulls/7/comments/5/replies "), "{replied:?}");
    assert!(replied[0].ends_with(r#"<{"body":"done"}>"#), "{replied:?}");
    site.answer("mutated", &json!({ "data": { "resolveReviewThread": { "thread": { "isResolved": true } } } }));
    let resolved = sent(&["resolve", "7", "PRRT_a"]);
    assert!(resolved[0].contains("PRRT_a") && resolved[0].contains("resolveReviewThread"), "{resolved:?}");
    let updated = sent(&["update-branch", "7"]);
    assert!(updated[0].contains("repos/o/r/pulls/7/update-branch"), "{updated:?}");
    assert!(updated[0].ends_with(&format!(r#"<{{"expected_head_sha":"{HEAD}"}}>"#)), "{updated:?}");

    // 之後自動合併，與反悔：都對 MR 所在的 repo
    let held = json!({ "node_id": "PR_7", "mergeable_state": "blocked", "state": "open", "head": { "sha": HEAD } });
    site.answer("get-repos_o_r_pulls_7", &held);
    for (name, set, extra) in [
        ("enablePullRequestAutoMerge", json!({}), &["--merge-method", "rebase"][..]),
        ("disablePullRequestAutoMerge", Value::Null, &["--undo"]),
    ] {
        let now = json!({ "state": "OPEN", "autoMergeRequest": set });
        site.answer("mutated", &json!({ "data": { name: { "pullRequest": now } } }));
        let asked = sent(&[&["auto-merge", "7"], extra].concat());
        assert!(asked.len() == 1 && asked[0].contains(name) && asked[0].contains("PR_7"), "{asked:?}");
        assert_eq!(asked[0].contains("REBASE") && asked[0].contains(HEAD), name.starts_with("enable"), "{asked:?}");
    }
}

#[test]
fn a_description_changed_by_someone_else_is_not_overwritten() {
    let site = github();
    let card = site.json(&["mr", "edit", "7", "--body", "new"]);
    site.answer("get-repos_o_r_pulls_7", &json!({ "body": "theirs", "state": "open", "head": { "sha": HEAD } }));
    let said = site.refused(&["approval", "approve", card["id"].as_str().unwrap()]);
    assert!(said.contains("changed on the website"), "{said}");
    assert_eq!(site.sent(), Vec::<String>::new());
    for (arguments, reason) in [
        (&["mr", "edit", "7"][..], "Say what to change"),
        (&["mr", "edit", "7", "--add-reviewer", "@me"], "user name alone"),
        (&["mr", "edit", "7", "--add-reviewer", "a/b/c"], "user name alone"),
        (&["mr", "reply", "7", "nope", "--body", "x"], "no conversation"),
        (&["approval", "add", "github:resolve", "--target", "7"], "`mr resolve`"),
    ] {
        let answer = site.refused(arguments);
        assert!(answer.contains(reason), "{arguments:?}: {answer}");
    }
}

#[test]
fn a_merge_request_is_changed_in_gitlabs_words() {
    let site = Site::new("git@gitlab.com:g/r.git");
    let request = json!({ "iid": 7, "title": "t", "description": "old", "state": "opened", "sha": HEAD,
        "web_url": "https://gitlab.com/g/r/-/merge_requests/7", "author": { "username": "mei" },
        "source_branch": "f", "target_branch": "main", "source_project_id": 1, "target_project_id": 1 });
    let at = |what: &str| format!("get-projects_g_2Fr_merge_requests_7{what}");
    for name in [at(""), at("_include_diverged_commits_count_true"), "get-projects__id_merge_requests_7".to_owned()] {
        site.answer(&name, &request);
    }
    site.answer(&at("_approvals"), &json!({ "approved_by": [] }));
    site.answer("get-user", &json!({ "username": "mei" }));
    let note = json!({ "id": 9, "body": "why", "author": { "username": "lin" }, "resolvable": true });
    let talk = json!([{ "id": "abc", "individual_note": false, "notes": [note] }]);
    site.answer(&at("_discussions_per_page_100_page_1"), &talk);
    let sent = |arguments: &[&str]| site.approved(&[&["mr"], arguments].concat());
    assert_eq!(
        sent(&["edit", "7", "--body", "new", "--draft", "--remove-reviewer", "lin"]),
        ["mr update 7 --reviewer=-lin --description=new --draft --repo=https://gitlab.com/g/r <>"]
    );
    let replied = sent(&["reply", "7", "abc", "--body", "done"]);
    assert!(replied[0].contains("projects/g%2Fr/merge_requests/7/discussions/abc/notes"), "{replied:?}");
    let resolved = sent(&["resolve", "7", "abc", "--undo"]);
    assert!(resolved[0].contains("--method=PUT") && resolved[0].ends_with(r#"<{"resolved":false}>"#), "{resolved:?}");
    assert!(sent(&["update-branch", "7"])[0].contains("projects/g%2Fr/merge_requests/7/rebase"));
}

/// 合併過的在 GitHub 也算已關閉，要另外排除；GitLab 的搜尋放在網址裡，特殊字元要換掉
#[test]
fn mrs_are_found_by_state_and_text() {
    let site = Site::new("git@github.com:o/r.git");
    site.answer(
        "prs",
        &json!([{ "number": 3, "title": "t", "state": "CLOSED", "isDraft": false, "url": "u",
        "author": { "login": "lin" }, "updatedAt": "2026-01-01T00:00:00Z" }]),
    );
    let found = site.json(&["mr", "list", "--state", "closed", "--search", "a & b"]);
    assert_eq!((&found[0]["reference"], &found[0]["note"]), (&json!("#3"), &json!("lin")));
    site.json(&["mr", "list", "--state", "merged"]);
    let asked = |state: &str, search: &str| {
        format!(
            "pr list --state={state} --limit=50 --search={search} --json=number,title,state,isDraft,url,author,updatedAt"
        )
    };
    assert_eq!(
        site.sent(),
        [asked("closed", "a & b is:unmerged sort:updated-desc"), asked("merged", "sort:updated-desc")]
    );

    let other = Site::new("git@gitlab.com:g/r.git");
    let draft = json!([{ "iid": 4, "title": "t", "state": "opened", "draft": true, "web_url": "u",
        "author": { "username": "mei" }, "updated_at": "d" }]);
    let at = "get-projects__id_merge_requests_state_opened_order_by_updated_at_per_page_50_search_a_20_26_20b";
    other.answer(at, &draft);
    let drafts = other.json(&["mr", "list", "--search", "a & b"]);
    assert_eq!(
        (&drafts[0]["reference"], &drafts[0]["note"], &drafts[0]["updated"]),
        (&json!("!4"), &json!("Draft"), &json!("d"))
    );
}
