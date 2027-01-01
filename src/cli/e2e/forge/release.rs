//! `release` 的命令：`gh`、`glab` 是假的。發 release 只提出核可卡片，核可了才送。

use std::process::Command;

use serde_json::json;

use super::tracker::Site;

/// v1 之後還有一個 commit 的 repo；回傳 v1 與現在的 commit
fn history(site: &Site) -> [String; 2] {
    let git = |arguments: &[&str]| {
        let mut command = Command::new("git");
        command.arg("-C").arg(site.work()).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]);
        let done = command.args(["-c", "commit.gpgsign=false"]).args(arguments).output().unwrap();
        assert!(done.status.success(), "{arguments:?}");
        String::from_utf8(done.stdout).unwrap().trim().to_owned()
    };
    for arguments in [
        &["commit", "-q", "--allow-empty", "--no-verify", "-m", "first"][..],
        &["tag", "v1"],
        &["commit", "-q", "--allow-empty", "--no-verify", "-m", "second"],
    ] {
        git(arguments);
    }
    [git(&["rev-parse", "v1"]), git(&["rev-parse", "HEAD"])]
}

#[test]
fn a_release_is_read_prepared_and_published_only_after_approval() {
    let site = Site::new("git@github.com:o/r.git");
    let [first, now] = history(&site);
    let one = json!({ "tag_name": "v1", "name": "One", "body": "b", "html_url": "u", "assets": [] });
    site.answer("get-repos__owner___repo__releases_per_page_30", &json!([one]));
    site.answer("get-repos__owner___repo__releases_tags_v1", &one);
    assert_eq!(site.json(&["release", "list"])[0]["title"], "One");
    assert_eq!(site.json(&["release", "view", "v1"])["body"], "b");
    assert_eq!(site.json(&["release", "notes", "v2"]), json!({ "since": "v1", "notes": "- second" }));
    assert_eq!(site.json(&["release", "notes", "v1"]), json!({ "since": null, "notes": "- first" }));
    let create = |tag: &str| site.approved(&["release", "create", tag, "--body=--web", "--draft"]);
    assert_eq!(create("v2"), [format!("release create v2 --notes-file=- --title=v2 --target={now} --draft <--web>")]);
    // 已經有的標籤：它指到的 commit，不是現在的
    assert_eq!(create("v1"), [format!("release create v1 --notes-file=- --title=v1 --target={first} --draft <--web>")]);
    assert!(site.refused(&["release", "create", "a b", "--body", "b"]).contains("tag"));
}

#[test]
fn gitlab_gets_the_same_release_without_a_draft() {
    let site = Site::new("git@gitlab.com:g/r.git");
    let [_, now] = history(&site);
    assert!(site.refused(&["release", "create", "v2", "--body", "b", "--draft"]).contains("GitLab"));
    let made = site.approved(&["release", "create", "v2", "--title", "Two", "--body", "b"]);
    assert!(made[0].starts_with("api --method=POST projects/:id/releases "), "{made:?}");
    let body = json!({ "tag_name": "v2", "name": "Two", "description": "b", "ref": now });
    assert!(made[0].ends_with(&format!("<{body}>")), "{made:?}");
}
