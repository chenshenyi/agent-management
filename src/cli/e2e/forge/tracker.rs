//! issue 與里程碑的命令：`gh`、`glab` 是假的，寫的動作記在 `sent`。命令只提出核可卡片，核可了才送。

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::end_to_end::command;

/// 讀的照第一、二個參數或網址回答；其他的是寫，一次一行記下參數與 stdin
const FAKE: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
say() { [ -e "$1" ] || { echo "404 $1" >&2; exit 1; }; cat "$1"; exit; }
case "$1 $2" in
"issue list") case "$*" in *--assignee=@me*) say list-mine;; *) say list;; esac;;
"issue view") say view;;
"pr view") say pr;;
"pr list") printf '%s\n' "$*" >> sent; say prs;;
"api --method=GET")
  for one; do case "$one" in api|--*) ;; *) at=$one;; esac; done
  say "get-$(printf %s "$at" | tr '/?&=%{}:' '________')";;
esac
body=
case "$*" in *=-*) body=$(cat);; esac
case "$body" in '{"query":"query('*) say graphql;; '{"query":"mutation'*) printf '%s\n' "$body" >> sent; say mutated;; esac
printf '%s <%s>\n' "$*" "$body" >> sent
echo '{"html_url":"https://x/m/1","web_url":"https://x/m/1"}'"#;

pub(super) struct Site {
    root: TempDir,
    work: PathBuf,
}

impl Site {
    pub(super) fn new(remote: &str) -> Self {
        let root = TempDir::new().unwrap();
        let (work, bin) = (root.path().join("work"), root.path().join("bin"));
        for folder in [&work, &bin] {
            fs::create_dir_all(folder).unwrap();
        }
        for name in ["gh", "glab"] {
            fs::write(bin.join(name), FAKE).unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        for arguments in [vec!["init", "-q", "-b", "main"], vec!["remote", "add", "origin", remote]] {
            assert!(Command::new("git").arg("-C").arg(&work).args(arguments).status().unwrap().success());
        }
        Self { root, work }
    }

    pub(super) fn work(&self) -> &Path {
        &self.work
    }

    /// 做得成，不看印了什麼
    pub(super) fn does(&self, arguments: &[&str]) {
        assert!(self.run(arguments).status.success(), "{arguments:?}");
    }

    /// 匯入這個 repo
    pub(super) fn import(&self) {
        self.does(&["root", "add", self.work.to_str().unwrap()]);
    }

    /// 假工具怎麼回答
    pub(super) fn answer(&self, name: &str, value: &Value) {
        fs::write(self.root.path().join("bin").join(name), value.to_string()).unwrap();
    }

    fn run(&self, arguments: &[&str]) -> Output {
        let path = format!("{}:{}", self.root.path().join("bin").display(), env::var("PATH").unwrap());
        // 假工具沒接到的話，真的那個在暫存的設定位置也是沒登入的
        let mut asked = command(self.root.path());
        asked.env("GH_CONFIG_DIR", self.root.path()).env("GLAB_CONFIG_DIR", self.root.path());
        asked.args(arguments).current_dir(&self.work).env("PATH", path).output().unwrap()
    }

    pub(super) fn json(&self, arguments: &[&str]) -> Value {
        let done = self.run(&[arguments, &["--json"]].concat());
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        serde_json::from_slice(&done.stdout).unwrap()
    }

    pub(super) fn refused(&self, arguments: &[&str]) -> String {
        let done = self.run(arguments);
        assert!(!done.status.success(), "{arguments:?} should be refused");
        String::from_utf8_lossy(&done.stderr).into_owned()
    }

    /// 送出去的；讀過就清掉
    pub(super) fn sent(&self) -> Vec<String> {
        let file = self.root.path().join("bin/sent");
        let text = fs::read_to_string(&file).unwrap_or_default();
        drop(fs::remove_file(file));
        text.lines().map(str::to_owned).collect()
    }

    /// 提出、確認還沒送、核可，回傳送出去的
    pub(super) fn approved(&self, arguments: &[&str]) -> Vec<String> {
        let card = self.json(arguments);
        assert_eq!(self.sent(), Vec::<String>::new(), "{arguments:?} sends nothing by itself");
        let done = self.json(&["approval", "approve", card["id"].as_str().unwrap()]);
        assert_eq!(done["state"], "done", "{arguments:?}: {done}");
        self.sent()
    }
}

/// 改 issue 的每一種，除了里程碑
const EDIT: [&str; 13] = [
    "issue",
    "edit",
    "4",
    "--add-label",
    "bug",
    "--add-label",
    "help wanted",
    "--remove-label",
    "ui",
    "--add-assignee",
    "mei",
    "--remove-assignee",
    "lin",
];

#[test]
fn github_is_written_to_only_after_approval() {
    let site = Site::new("git@github.com:o/r.git");
    assert_eq!(site.approved(&["issue", "comment", "4", "--body=--web"]), ["issue comment 4 --body-file=- <--web>"]);
    assert_eq!(site.approved(&["issue", "close", "4"]), ["issue close 4 <>"]);
    assert_eq!(site.approved(&["issue", "close", "4", "--body", "done"]), ["issue close 4 --comment=done <>"]);
    assert_eq!(site.approved(&["issue", "reopen", "4"]), ["issue reopen 4 <>"]);
    let create =
        ["issue", "create", "--title", "T", "--body", "B", "--label", "bug", "--label", "ui", "--milestone", "1.0"];
    assert_eq!(
        site.approved(&create),
        ["issue create --title=T --label=bug --label=ui --milestone=1.0 --body-file=- <B>"]
    );
    assert_eq!(
        site.approved(&[&EDIT[..], &["--milestone", "2026"]].concat()),
        ["issue edit 4 --add-label=bug --add-label=help wanted --remove-label=ui --add-assignee=mei \
          --remove-assignee=lin --milestone=2026 <>"]
    );
    assert_eq!(site.approved(&["issue", "edit", "4", "--no-milestone"]), ["issue edit 4 --remove-milestone <>"]);
    // 換內文的卡片記著現在的：核可時網站上已經不一樣就不送
    site.answer("view", &json!({ "number": 4, "title": "t", "body": "old", "state": "OPEN" }));
    site.answer("get-repos__owner___repo__issues_4", &json!({ "body": "old" }));
    let reworded = ["issue", "edit", "4", "--title", "T", "--body", "new"];
    assert_eq!(site.approved(&reworded), ["issue edit 4 --title=T --body-file=- <new>"]);

    let made = site.approved(&["milestone", "create", "--title", "1.0", "--due", "2027-01-31"]);
    assert!(made[0].starts_with("api --method=POST repos/{owner}/{repo}/milestones --header="), "{made:?}");
    assert!(made[0].ends_with(r#"<{"due_on":"2027-01-31T12:00:00Z","title":"1.0"}>"#), "{made:?}");
    site.answer("get-repos__owner___repo__milestones_3", &json!({ "number": 3, "title": "1.0", "state": "open" }));
    let closed = site.approved(&["milestone", "close", "3"]);
    assert!(closed[0].starts_with("api --method=PATCH repos/{owner}/{repo}/milestones/3 "), "{closed:?}");
    assert!(closed[0].ends_with(r#"<{"state":"closed"}>"#), "{closed:?}");
    assert!(site.approved(&["milestone", "reopen", "3"])[0].ends_with(r#"<{"state":"open"}>"#));
}

#[test]
fn gitlab_is_written_to_only_after_approval() {
    let site = Site::new("git@gitlab.com:g/r.git");
    assert_eq!(site.approved(&["issue", "comment", "4", "--body", "hi"]), ["issue note 4 --message=hi <>"]);
    assert_eq!(site.approved(&["issue", "close", "4"]), ["issue close 4 <>"]);
    assert_eq!(site.approved(&["issue", "reopen", "4"]), ["issue reopen 4 <>"]);
    let create =
        ["issue", "create", "--title", "T", "--body", "B", "--label", "bug", "--label", "ui", "--milestone", "1.0"];
    assert_eq!(
        site.approved(&create),
        ["issue create --yes --title=T --description=B --label=bug,ui --milestone=1.0 <>"]
    );
    assert_eq!(
        site.approved(&[&EDIT[..], &["--milestone", "1.0"]].concat()),
        ["issue update 4 --label=bug --label=help wanted --unlabel=ui --assignee=+mei --assignee=-lin \
          --milestone=1.0 <>"]
    );
    assert_eq!(site.approved(&["issue", "edit", "4", "--no-milestone"]), ["issue update 4 --milestone= <>"]);
    // 名稱全是數字的：glab 會當成代號，所以給它真的代號
    let same = json!([{ "id": 7, "title": "2026 Q1" }, { "id": 90, "title": "2026" }]);
    site.answer("get-projects__id_milestones_include_ancestors_true_title_2026", &same);
    assert_eq!(site.approved(&["issue", "edit", "4", "--milestone", "2026"]), ["issue update 4 --milestone=90 <>"]);
    let numbered = ["issue", "create", "--title", "T", "--body", "B", "--milestone", "2026"];
    assert_eq!(site.approved(&numbered), ["issue create --yes --title=T --description=B --milestone=90 <>"]);

    let made = site.approved(&["milestone", "create", "--title", "1.0", "--body", "d", "--due", "2027-01-31"]);
    assert!(made[0].starts_with("api --method=POST projects/:id/milestones "), "{made:?}");
    assert!(made[0].ends_with(r#"<{"description":"d","due_date":"2027-01-31","title":"1.0"}>"#), "{made:?}");
    site.answer("get-projects__id_milestones_90", &json!({ "id": 90, "title": "1.0", "state": "active" }));
    let closed = site.approved(&["milestone", "close", "90"]);
    assert!(closed[0].starts_with("api --method=PUT projects/:id/milestones/90 "), "{closed:?}");
    assert!(closed[0].ends_with(r#"<{"state_event":"close"}>"#), "{closed:?}");
    assert!(site.approved(&["milestone", "reopen", "90"])[0].ends_with(r#"<{"state_event":"activate"}>"#));
}

#[test]
fn what_is_refused_or_sent_back_never_reaches_the_site() {
    for remote in ["git@github.com:o/r.git", "git@gitlab.com:g/r.git"] {
        let site = Site::new(remote);
        for (arguments, reason) in [
            (&["issue", "comment", "4"][..], "Content is required"),
            (&["issue", "create", "--title", "T"], "Content is required"),
            (&["issue", "create", "--title", "T", "--body", "B", "--label", "a,b"], "without commas"),
            (&["issue", "edit", "4"], "Say what to change"),
            (&["issue", "edit", "4", "--add-label", "a,b"], "without commas"),
            (&["issue", "edit", "4", "--add-assignee", "@me"], "user name alone"),
            (&["issue", "edit", "4", "--remove-assignee=-lin"], "user name alone"),
            (&["issue", "edit", "4", "--add-label", "a", "--remove-label", "a"], "both added and removed"),
            (&["issue", "edit", "4", "--milestone", ""], "--no-milestone"),
            (&["approval", "add", "github:issue-edit", "--target", "4"], "`issue edit`"),
            (&["milestone", "create", "--title", "1.0", "--due", "tomorrow"], "YYYY-MM-DD"),
            (&["milestone", "close", "7"], "404"),
        ] {
            let said = site.refused(arguments);
            assert!(said.contains(reason), "{remote} {arguments:?}: {said}");
        }
        assert_eq!(site.json(&["approval", "list"]), json!([]), "{remote}");
        let card = site.json(&["issue", "close", "4"]);
        site.json(&["approval", "reject", card["id"].as_str().unwrap()]);
        assert_eq!(site.sent(), Vec::<String>::new(), "{remote}");
    }
}

#[test]
fn github_issues_are_listed_with_mine_first() {
    let site = Site::new("git@github.com:o/r.git");
    let issue = |number: u64, title: &str| {
        json!({ "number": number, "title": title, "url": format!("https://github.com/o/r/issues/{number}"),
            "state": "OPEN", "updatedAt": "2026-01-01T00:00:00Z", "labels": [{ "name": "bug" }], "assignees": [] })
    };
    site.answer("list", &json!([issue(1, "Slow"), issue(2, "Crash")]));
    site.answer("list-mine", &json!([issue(2, "Crash")]));
    let found = site.json(&["issue", "list"]);
    assert_eq!((&found[0]["number"], &found[0]["mine"], &found[1]["number"]), (&json!(2), &json!(true), &json!(1)));
    assert_eq!(site.json(&["issue", "list", "--mine"]).as_array().unwrap().len(), 1);
    assert_eq!(site.json(&["issue", "list", "--search", "slow"])[0]["number"], 1);
}

/// 一頁滿了才問下一頁
#[test]
fn what_an_issue_can_be_given_is_read_from_the_site() {
    let site = Site::new("git@github.com:o/r.git");
    let many: Vec<Value> = (0..100).map(|number| json!({ "name": format!("l{number}") })).collect();
    let at = |what: &str| format!("get-repos__owner___repo__{what}");
    site.answer(&at("labels_per_page_100_page_1"), &json!(many));
    site.answer(&at("labels_per_page_100_page_2"), &json!([{ "name": "last" }]));
    site.answer(&at("assignees_per_page_100_page_1"), &json!([{ "login": "mei" }]));
    site.answer(&at("milestones_state_open_per_page_100_page_1"), &json!([{ "title": "1.0" }]));
    let found = site.json(&["issue", "choices"]);
    assert_eq!((found["labels"].as_array().unwrap().len(), &found["labels"][100]), (101, &json!("last")));
    assert_eq!((&found["people"], &found["milestones"]), (&json!(["mei"]), &json!(["1.0"])));

    let other = Site::new("git@gitlab.com:g/r.git");
    let first = |what: &str| format!("get-projects__id_{what}_per_page_100_page_1");
    other.answer(&first("labels"), &json!([{ "name": "ui" }]));
    other.answer(&first("members_all"), &json!([{ "username": "lin" }]));
    other.answer(&first("milestones_state_active_include_ancestors_true"), &json!([]));
    assert_eq!(other.json(&["issue", "choices"]), json!({ "labels": ["ui"], "people": ["lin"], "milestones": [] }));
}

#[test]
fn gitlab_issues_and_milestones_are_read() {
    let site = Site::new("git@gitlab.com:g/r.git");
    let one = json!({ "iid": 4, "title": "t", "state": "opened", "web_url": "u", "description": "d" });
    site.answer("get-projects__id_issues_4", &one);
    let notes = json!([
        { "author": { "username": "a" }, "body": "added ~bug", "system": true },
        { "id": 12, "author": { "username": "b" }, "body": "why?", "system": false, "created_at": "d" },
    ]);
    site.answer("get-projects__id_issues_4_notes_sort_asc_order_by_created_at_per_page_100", &notes);
    let detail = site.json(&["issue", "view", "4"]);
    assert_eq!(
        (&detail["body"], &detail["comments"]),
        (&json!("d"), &json!([{ "id": "issue-note:12", "author": "b", "body": "why?", "at": "d", "mine": false }])),
        "without knowing who is signed in nothing is one's own"
    );
    site.answer("get-user", &json!({ "username": "b" }));
    assert_eq!(site.json(&["issue", "view", "4"])["comments"][0]["mine"], true);
    // 一行 `/merge` 之類的會被 GitLab 當成指令
    let command = site.refused(&["issue", "edit-comment", "4", "issue-note:12", "--body", "ok\n/close"]);
    assert!(command.contains("as a command"), "{command}");
    site.answer("get-projects__id_issues_4_notes_12", &json!({ "body": "why?" }));
    let changed = site.approved(&["issue", "edit-comment", "4", "issue-note:12", "--body", "because"]);
    assert!(changed[0].starts_with("api --method=PUT projects/:id/issues/4/notes/12 "), "{changed:?}");
    assert!(changed[0].ends_with(r#"<{"body":"because"}>"#), "{changed:?}");
    let items = json!([{ "iid": 4, "title": "t", "state": "closed", "web_url": "u" }]);
    site.answer("get-projects__id_milestones_90_issues_per_page_100", &items);
    site.answer("get-projects__id_milestones_90_merge_requests_per_page_100", &json!([]));
    let under = site.json(&["milestone", "view", "90"]);
    assert_eq!((&under[0]["number"], &under[0]["open"]), (&json!(4), &json!(false)));
}

/// 只改自己的；等核可時在網站上又改過的不蓋掉
#[test]
fn an_own_comment_on_a_github_issue_is_changed_only_after_approval() {
    let site = Site::new("git@github.com:o/r.git");
    let note = |number: u64, mine: bool, body: &str| {
        json!({ "id": "IC_x", "url": format!("https://github.com/o/r/issues/4#issuecomment-{number}"),
            "viewerDidAuthor": mine, "body": body, "author": { "login": "lin" } })
    };
    let notes = json!([note(5, false, "Why?"), note(6, true, "Becuase")]);
    site.answer("view", &json!({ "number": 4, "title": "t", "body": "b", "state": "OPEN", "comments": notes }));
    assert_eq!(site.json(&["issue", "view", "4"])["comments"][1]["id"], "talk:6");
    let edit = |id: &'static str, body: &'static str| ["issue", "edit-comment", "4", id, "--body", body];
    assert!(site.refused(&edit("talk:5", "No")).contains("Only your own"));
    assert!(site.refused(&edit("talk:6", "Becuase ")).contains("Nothing changed"));
    assert!(site.refused(&edit("talk:9", "x")).contains("No comment “talk:9” on this issue"));
    assert!(site.refused(&edit("talk:6", "")).contains("Content is required"));
    let card = site.json(&edit("talk:6", "Because"))["id"].as_str().unwrap().to_owned();
    assert!(site.refused(&edit("talk:6", "again")).contains("already waiting"));
    let at = "get-repos__owner___repo__issues_comments_6";
    site.answer(at, &json!({ "body": "Changed elsewhere" }));
    assert!(site.refused(&["approval", "approve", &card]).contains("changed on the website"));
    assert_eq!(site.sent(), Vec::<String>::new());
    site.answer(at, &json!({ "body": "Becuase" }));
    site.json(&["approval", "approve", &card]);
    let sent = site.sent();
    assert!(sent[0].starts_with("api --method=PATCH repos/{owner}/{repo}/issues/comments/6 "), "{sent:?}");
    assert!(sent[0].ends_with(r#"<{"body":"Because"}>"#), "{sent:?}");
}
