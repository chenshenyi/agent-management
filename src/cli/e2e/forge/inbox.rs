//! `inbox` 的命令：`gh`、`glab` 是假的，標成已讀的記在 `sent`。

use serde_json::json;

use super::tracker::Site;

#[test]
fn notifications_of_every_repo_are_listed_and_marked_by_id() {
    let site = Site::new("git@github.com:o/r.git");
    site.import();
    let one = |id: &str, place: &str, number: u64| {
        json!({
            "id": id, "reason": "mention", "updated_at": format!("2026-12-30T00:00:0{id}Z"),
            "subject": { "title": "t", "type": "Issue", "url": format!("https://api.github.com/repos/{place}/issues/{number}") },
            "repository": { "full_name": place },
        })
    };
    site.answer("get-notifications_per_page_50_page_1", &json!([one("1", "o/r", 4), one("2", "x/y", 5)]));
    let found = site.json(&["inbox", "list"]);
    assert_eq!(found[0]["id"], "github.com:2", "the newest first");
    assert_eq!((&found[0]["repository"], &found[0]["kind"]), (&json!("github.com/x/y"), &json!("issue")));
    assert_eq!(found[1]["url"], "https://github.com/o/r/issues/4");

    // 有一個不對就全部不送
    for wrong in ["github.com:x", "gitlab.com:1", "1", "github.com:1/../2"] {
        assert!(site.refused(&["inbox", "read", "github.com:1", wrong]).contains(wrong));
    }
    assert_eq!(site.sent(), Vec::<String>::new());
    site.json(&["inbox", "read", "github.com:1", "github.com:2"]);
    let call = |id: u8| format!("api --method=PATCH --hostname=github.com notifications/threads/{id} <>");
    assert_eq!(site.sent(), [call(1), call(2)]);
}

#[test]
fn gitlab_has_to_dos_and_says_which_server_did_not_answer() {
    let site = Site::new("git@gitlab.example.com:g/r.git");
    assert!(site.refused(&["inbox", "list"]).contains("None of your repos"), "nothing imported yet");
    site.import();
    site.does(&["extension", "disable", "gitlab"]);
    assert!(site.refused(&["inbox", "list"]).contains("extension enable gitlab"));
    site.does(&["extension", "enable", "gitlab"]);
    assert!(site.refused(&["inbox", "list"]).contains("gitlab.example.com: 404"));
    let todo = json!({ "id": 9, "action_name": "assigned", "target_type": "MergeRequest", "target_url": "u",
        "target": { "iid": 7, "title": "t" }, "project": { "path_with_namespace": "g/r" }, "created_at": "a" });
    site.answer("get-todos_state_pending_per_page_100", &json!([todo]));
    let found = site.json(&["inbox", "list"]);
    assert_eq!((&found[0]["reference"], &found[0]["kind"]), (&json!("!7"), &json!("mr")));
    site.json(&["inbox", "read", "gitlab.example.com:9"]);
    assert_eq!(site.sent(), ["api --method=POST --hostname=gitlab.example.com todos/9/mark_as_done <>"]);
}
