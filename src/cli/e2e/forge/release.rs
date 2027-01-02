//! `release` 的命令：`gh`、`glab` 是假的。發 release 只提出核可卡片，核可了才送。

use std::fs;
use std::process::Command;

use serde_json::{Value, json};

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

/// 已經有的一個；`draft` 只能從清單找
fn existing(site: &Site, draft: bool, notes: &str) {
    let file = json!({ "name": "old.zip", "browser_download_url": "u", "size": 1 });
    let one = json!({ "id": 7, "tag_name": "v1", "name": "One", "body": notes, "draft": draft, "html_url": "https://x/r",
        "assets": [file] });
    site.answer("get-repos__owner___repo__releases_per_page_30", &json!([one]));
}

#[test]
fn an_existing_release_is_changed_only_after_approval() {
    let site = Site::new("git@github.com:o/r.git");
    existing(&site, false, "old");
    let at = |method: &str| format!("api --method={method} repos/{{owner}}/{{repo}}/releases/7");
    let sends = |body: &str| format!("{} --header=Content-Type: application/json --input=- <{body}>", at("PATCH"));
    // 只送有改的欄位
    assert_eq!(
        site.approved(&["release", "edit", "v1", "--title", "Two", "--body", "old"]),
        [sends(r#"{"name":"Two"}"#)]
    );
    assert_eq!(site.approved(&["release", "edit", "v1", "--body=--web"]), [sends(r#"{"body":"--web"}"#)]);
    assert!(site.refused(&["release", "edit", "v1", "--title", "One", "--body", "old"]).contains("Nothing changed"));
    assert!(site.refused(&["release", "edit", "v1", "--body", ""]).contains("notes"));
    // 標籤不動
    assert_eq!(site.approved(&["release", "delete", "v1"]), [format!("{} <>", at("DELETE"))]);
    assert!(site.refused(&["release", "publish", "v1"]).contains("not a draft"));
    existing(&site, true, "old");
    assert_eq!(site.approved(&["release", "publish", "v1"]), [sends(r#"{"draft":false}"#)]);
    // 提出之後別人改過說明：改的與發的都不送
    for arguments in [&["release", "edit", "v1", "--body", "new"][..], &["release", "publish", "v1"]] {
        existing(&site, true, "old");
        let card = site.json(arguments);
        existing(&site, true, "someone else");
        let id = card["id"].as_str().unwrap();
        assert!(site.refused(&["approval", "approve", id]).contains("changed on the website"));
        assert_eq!(site.sent(), Vec::<String>::new());
    }
    // 直接用分類提的說要用哪個命令
    assert!(site.refused(&["approval", "add", "github:release-upload", "--target", "v1"]).contains("release upload"));
    assert!(site.refused(&["approval", "add", "github:release-edit", "--target", "v1"]).contains("release edit"));
}

#[test]
fn files_are_uploaded_only_when_they_are_still_the_same() {
    let site = Site::new("git@github.com:o/r.git");
    existing(&site, false, "old");
    let work = site.work().canonicalize().unwrap();
    for name in ["a b.zip", "[c].zip", "old.zip"] {
        fs::write(work.join(name), name).unwrap();
    }
    let sent = |name: &str| format!("release upload v1 {} <>", work.join(name).display());
    assert_eq!(site.approved(&["release", "upload", "v1", "a b.zip", "[c].zip"]), [sent("a b.zip"), sent("[c].zip")]);
    let unsent = |card: &Value| site.refused(&["approval", "approve", card["id"].as_str().unwrap()]);
    // 網站上已經有同名的
    assert!(unsent(&site.json(&["release", "upload", "v1", "old.zip"])).contains("old.zip"));
    // 卡片上看得到是哪一個檔案；提出之後換過就不送
    let card = site.json(&["release", "upload", "v1", "a b.zip"]);
    let shown = site.json(&["approval", "show", card["id"].as_str().unwrap()]);
    assert_eq!(shown["content"]["files"][0]["path"], work.join("a b.zip").to_str().unwrap());
    fs::write(work.join("a b.zip"), "other").unwrap();
    assert!(unsent(&card).contains("not the same file"));
    assert_eq!(site.sent(), Vec::<String>::new());
    assert!(site.refused(&["release", "upload", "v1", "nope.zip"]).contains("nope.zip"));
}

#[test]
fn gitlab_releases_are_changed_by_their_tag() {
    let site = Site::new("git@gitlab.com:g/r.git");
    let one = json!({ "tag_name": "v1", "name": "One", "description": "old", "_links": { "self": "https://x/r" } });
    site.answer("get-projects__id_releases_v1", &one);
    let told = site.approved(&["release", "edit", "v1", "--title", "Two", "--body", "new"]);
    assert!(told[0].starts_with("api --method=PUT projects/:id/releases/v1 "), "{told:?}");
    assert!(told[0].ends_with(r#"<{"description":"new","name":"Two"}>"#), "{told:?}");
    assert_eq!(site.approved(&["release", "delete", "v1"]), ["api --method=DELETE projects/:id/releases/v1 <>"]);
    assert!(site.refused(&["release", "publish", "v1"]).contains("not a draft"));
}
