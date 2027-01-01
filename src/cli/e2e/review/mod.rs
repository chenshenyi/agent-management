//! review 一個 MR 的端到端測試：remote 看起來是 GitHub，抓的其實是本機的 bare repo；`gh` 是假的，只記下送出的內容。

mod auto;
mod gitlab;
mod merge;

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::end_to_end::command;

/// 照號碼回答：`view-7`、`talk-7`、`live-7`；沒有 `search` 時像是沒登入；送出的留在 `posted`，每次呼叫記在 `calls`
const GH: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
echo "$*" >> calls
for last; do :; done
case "$1 $2" in
"pr view") cat "view-${last##*/}";;
"pr list") cat list;;
"pr review") ;;
"search prs") [ -e search ] || { echo "not signed in" >&2; exit 4; }; cat search;;
"api graphql") for one; do case "$one" in number=*) cat "talk-${one#number=}";; esac; done;;
"api --method=PATCH") cat > posted; echo "{\"html_url\":\"https://x/1\"}";;
"api --method=POST") cat > posted; echo 'https://github.com/o/.github/pull/7#pullrequestreview-1';;
"api --method=GET") case "$last" in */comments/*) cat "comment-${last##*/}";; *) cat "live-${last##*/}";; esac;;
*) echo "unexpected: $*" >&2; exit 1;;
esac"#;

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// 本機的「GitHub」與一份 clone；repo 叫 `.github`，這種名稱不能直接放進 ref
pub struct Hub {
    root: TempDir,
    bare: PathBuf,
    pub work: PathBuf,
}

/// 一到 `last` 行，`changed` 的那幾行改過
fn numbered(last: usize, changed: &[usize]) -> String {
    let line = |at: usize| format!("{}{at}\n", if changed.contains(&at) { "new " } else { "line " });
    (1..=last).map(line).collect()
}

impl Hub {
    pub fn new() -> Self {
        let root = TempDir::new().unwrap();
        let (bare, work, bin) = (root.path().join("hub.git"), root.path().join("work"), root.path().join("bin"));
        for folder in [&work, &bin] {
            fs::create_dir_all(folder).unwrap();
        }
        script(&bin.join("gh"), GH);
        script(&bin.join("connect"), &format!("#!/bin/sh\nexec git upload-pack '{}'\n", bare.display()));
        let made = Self { root, bare, work };
        made.git(&["init", "-q", "--bare", "-b", "main", made.bare.to_str().unwrap()]);
        made.git(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("commit.gpgsign", "false"),
            ("ssh.variant", "simple"),
            ("core.sshCommand", bin.join("connect").to_str().unwrap()),
        ] {
            made.git(&["config", key, value]);
        }
        made.git(&["remote", "add", "origin", "git@github.com:o/.github.git"]);
        made.git(&["-C", made.bare.to_str().unwrap(), "config", "uploadpack.allowAnySHA1InWant", "true"]);
        made.save("a.rs", &numbered(30, &[]), "start");
        made
    }

    pub fn git(&self, arguments: &[&str]) -> String {
        let done = Command::new("git").arg("-C").arg(&self.work).args(arguments).output().unwrap();
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8_lossy(&done.stdout).trim().to_owned()
    }

    pub fn save(&self, name: &str, text: &str, message: &str) {
        fs::write(self.work.join(name), text).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    /// 目前的 commit 放到「GitHub」的 `reference`
    pub fn push(&self, reference: &str) -> String {
        self.git(&["push", "-q", "--force", self.bare.to_str().unwrap(), &format!("HEAD:{reference}")]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// 某個 commit 放到網站的 `reference`
    fn push_commit(&self, commit: &str, reference: &str) {
        self.git(&["push", "-q", "--force", self.bare.to_str().unwrap(), &format!("{commit}:{reference}")]);
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.path().join("bin").join(name)
    }

    /// `gh` 怎麼回答第 `number` 個 MR
    pub fn answer(&self, number: u64, head: &str, extra: &Value, talk: &Value) {
        let mut view = json!({
            "number": number, "title": "Faster", "body": "Why it is faster", "state": "OPEN", "isDraft": false,
            "url": format!("https://github.com/o/.github/pull/{number}"), "author": { "login": "mei" },
            "baseRefName": "main", "baseRefOid": "", "headRefName": "faster", "isCrossRepository": false
        });
        view.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        fs::write(self.file(&format!("view-{number}")), view.to_string()).unwrap();
        fs::write(self.file("list"), format!("[{view}]")).unwrap();
        let talk = json!({ "data": { "repository": { "pullRequest": talk } } });
        fs::write(self.file(&format!("talk-{number}")), talk.to_string()).unwrap();
        fs::write(
            self.file(&format!("live-{number}")),
            json!({ "state": "open", "head": { "sha": head } }).to_string(),
        )
        .unwrap();
    }

    /// 網站上請你 review 的；`None` 是沒登入
    pub fn requested(&self, found: Option<&[(&str, &str)]>) {
        let Some(found) = found else {
            return drop(fs::remove_file(self.file("search")));
        };
        let one = |(url, updated): &(&str, &str)| json!({ "url": url, "title": "Faster", "updatedAt": updated });
        fs::write(self.file("search"), Value::Array(found.iter().map(one).collect()).to_string()).unwrap();
    }

    /// 把在這裡處理過的時間改成很久以前
    pub fn long_ago(&self) {
        let path = self.root.path().join("cache/agent-management/review-requests.json");
        let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for at in saved["handled"].as_object_mut().unwrap().values_mut() {
            *at = json!(at.as_i64().unwrap() - 3600);
        }
        fs::write(path, saved.to_string()).unwrap();
    }

    fn run(&self, arguments: &[&str]) -> Output {
        let path = format!("{}:{}", self.root.path().join("bin").display(), env::var("PATH").unwrap());
        let mut asked = command(self.root.path());
        asked.args(arguments).current_dir(&self.work).env("PATH", path).output().unwrap()
    }

    /// 後面不能再加 `--json` 的（值有好幾個的設定）
    fn done(&self, arguments: &[&str]) {
        let done = self.run(arguments);
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    }

    pub fn json(&self, arguments: &[&str]) -> Value {
        let done = self.run(&[arguments, &["--json"]].concat());
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        serde_json::from_slice(&done.stdout).unwrap_or_default()
    }

    /// 被拒絕的原因
    pub fn refused(&self, arguments: &[&str]) -> String {
        let done = self.run(arguments);
        assert!(!done.status.success(), "{arguments:?} should be refused");
        String::from_utf8_lossy(&done.stderr).into_owned()
    }

    pub fn calls(&self) -> usize {
        fs::read_to_string(self.file("calls")).unwrap_or_default().lines().count()
    }

    fn posted(&self) -> Option<Value> {
        fs::read_to_string(self.file("posted")).ok().map(|text| serde_json::from_str(&text).unwrap())
    }

    /// 還開著、還沒送的意見
    fn states(&self, number: &str) -> Vec<String> {
        let all = self.json(&["comment", "list", "--mr", number]);
        all.as_array().unwrap().iter().map(|one| one["state"].as_str().unwrap().to_owned()).collect()
    }

    /// 別人的 MR：改了 `a.rs` 的 2 與 28 行、`old.rs` 改名並刪掉一行。開出去之後 main 又往前走
    pub fn others(&self) -> String {
        self.save("old.rs", &numbered(12, &[]), "more");
        self.git(&["checkout", "-q", "-b", "theirs"]);
        self.git(&["mv", "old.rs", "new.rs"]);
        fs::write(self.work.join("new.rs"), numbered(12, &[]).replace("line 3\n", "")).unwrap();
        self.save("a.rs", &numbered(30, &[2, 28]), "faster");
        let head = self.push("refs/pull/7/head");
        self.git(&["checkout", "-q", "main"]);
        self.save("a.rs", &numbered(30, &[15]), "meanwhile");
        self.push("refs/heads/main");
        // 本機沒有那個分支，工作目錄還有自己沒 commit 的改動
        self.git(&["branch", "-q", "-D", "theirs"]);
        fs::write(self.work.join("a.rs"), "mine\n").unwrap();
        head
    }
}

#[test]
fn the_mr_of_someone_else_is_reviewed_without_checking_it_out() {
    let hub = Hub::new();
    let head = hub.others();
    let talk = json!({ "viewerDidAuthor": false, "reviewThreads": { "nodes": [
        { "isResolved": false, "path": "a.rs", "line": 2, "diffSide": "RIGHT",
          "comments": { "nodes": [{ "author": { "login": "lin" }, "body": "Why?", "url": "https://x/1" }] } },
        { "isResolved": true, "path": "a.rs", "line": 28,
          "comments": { "nodes": [{ "author": { "login": "lin" }, "body": "done", "url": "https://x/2" }] } },
    ] } });
    hub.answer(7, &head, &json!({}), &talk);

    assert!(hub.refused(&["review", "show", "7"]).contains("not open here"));
    let opened = hub.json(&["review", "open", "#7"]);
    assert_eq!((&opened["mr"], &opened["head"]), (&"github.com/o/.github#7".into(), &head.clone().into()));
    assert_eq!(
        (hub.git(&["branch", "--format=%(refname:short)"]), hub.git(&["status", "--short"])),
        ("main".into(), "M a.rs".into())
    );
    let asked = hub.calls();
    let shown = hub.json(&["review", "show", "7"]);
    let files: Vec<_> = shown["files"].as_array().unwrap().iter().map(|one| (&one["path"], &one["status"])).collect();
    assert_eq!(files, [(&"a.rs".into(), &"M".into()), (&"new.rs".into(), &"R".into())]);
    // 解決了的不列
    assert_eq!((shown["comments"].as_array().unwrap().len(), &shown["comments"][0]["author"]), (1, &"lin".into()));

    for (file, lines, text, removed) in [
        ("a.rs", "2", "Rename this", false),
        // 橫跨兩段 diff、diff 以外的：GitHub 不收，併進總評
        ("a.rs", "4-26", "Too long", false),
        ("a.rs", "15", "Same here", false),
        // 改名的檔案刪掉的行：行號是舊檔案的
        ("new.rs", "3", "Still needed", true),
        ("a.rs", "27-28", "Both", false),
    ] {
        let extra: &[&str] = if removed { &["--removed"] } else { &[] };
        hub.json(&[&["comment", "add", file, lines, text, "--mr", "7"], extra].concat());
    }
    // 程式碼是 MR 那一版的，不是工作目錄的；自己工作目錄的意見也不受影響
    let written = hub.json(&["comment", "list", "--mr", "7"]);
    assert_eq!((&written[0]["code"], &written[3]["code"]), (&json!(["new 2"]), &json!(["line 3"])));
    assert_eq!(hub.json(&["comment", "list"]), json!([]));
    // 沒有 checkout 那個分支：agent 改不到，不能送給它
    hub.refused(&["comment", "send", "--mr", "7"]);
    assert_eq!(hub.calls(), asked, "looking at it and writing comments needs no network");
    rejected_reviews_come_back(&hub, written[0]["id"].as_str().unwrap());
    approved_as_one_review(&hub, &head);

    // 關掉：抓下來的都清掉，意見留著
    hub.json(&["review", "close", "7"]);
    assert_eq!(hub.git(&["for-each-ref", "refs/agent-management-mr"]), "");
    hub.json(&["review", "open", "https://github.com/o/.github/pull/7"]);
    assert_eq!(hub.states("7").len(), 5);
}

/// 等核可的時候不給改，退回就變回還沒送
fn rejected_reviews_come_back(hub: &Hub, first: &str) {
    hub.json(&["review", "viewed", "7", "a.rs"]);
    assert_eq!(hub.json(&["review", "show", "7"])["files"][0]["viewed"], true);
    assert!(hub.refused(&["review", "viewed", "7", "nope.rs"]).contains("does not touch"));

    let sent = hub.json(&["review", "submit", "7", "--verdict", "request-changes", "--body", "Close."]);
    let card = sent["id"].as_str().unwrap();
    assert!(hub.states("7").iter().all(|one| one == "sent"));
    // 等核可的時候改不到卡片，所以不給改；也不能再放一張
    assert!(hub.refused(&["comment", "edit", first, "x", "--mr", "7"]).contains("waiting in Approvals"));
    assert!(hub.refused(&["comment", "rm", first, "--mr", "7"]).contains("waiting in Approvals"));
    assert!(hub.refused(&["review", "submit", "7", "--body", "again"]).contains("already waiting"));
    // 退回：意見變回還沒送
    hub.json(&["approval", "reject", card]);
    assert!(hub.states("7").iter().all(|one| one == "open"));
    assert!(hub.posted().is_none());
}

/// 送出去的是一個請求：在 diff 裡的放在行上，其他的併進總評
fn approved_as_one_review(hub: &Hub, head: &str) {
    let sent = hub.json(&["review", "submit", "7", "--verdict", "request-changes", "--body", "Close."]);
    let card = sent["id"].as_str().unwrap();
    hub.json(&["approval", "approve", card]);
    let posted = hub.posted().unwrap();
    assert_eq!((&posted["event"], &posted["commit_id"]), (&"REQUEST_CHANGES".into(), &head.into()));
    assert_eq!(
        posted["comments"],
        json!([
            { "path": "a.rs", "line": 2, "side": "RIGHT", "body": "Rename this" },
            { "path": "new.rs", "line": 3, "side": "LEFT", "body": "Still needed" },
            { "path": "a.rs", "line": 28, "start_line": 27, "side": "RIGHT", "start_side": "RIGHT", "body": "Both" },
        ])
    );
    let summary = posted["body"].as_str().unwrap();
    assert!(
        summary.starts_with("Close.\n\n`a.rs:4-26`") && summary.contains("```\nline 15\n```\n\nSame here"),
        "{summary}"
    );
    let done = hub.json(&["approval", "show", card]);
    assert_eq!(
        (&done["state"], &done["url"]),
        (&"done".into(), &"https://github.com/o/.github/pull/7#pullrequestreview-1".into())
    );
    // 送出去的卡片拿掉之後不會再送一次
    hub.json(&["approval", "rm", card]);
    assert!(hub.states("7").iter().all(|one| one == "sent"));
}

#[test]
fn nothing_is_sent_when_the_mr_moved_on_and_the_comments_come_back() {
    let hub = Hub::new();
    hub.push("refs/heads/main");
    hub.save("b.rs", "one\n", "add b");
    hub.save("a.rs", &numbered(30, &[2]), "faster");
    let first = hub.push("refs/pull/8/head");
    // 自己從 fork 開的
    let fork = json!({ "isCrossRepository": true, "headRefName": "main" });
    let talk = json!({ "viewerDidAuthor": true });
    hub.answer(8, &first, &fork, &talk);
    hub.json(&["review", "open", "8"]);
    for file in ["a.rs", "b.rs"] {
        hub.json(&["review", "viewed", "8", file]);
    }
    assert!(hub.refused(&["review", "submit", "8"]).contains("Write a summary"));
    assert!(hub.refused(&["review", "submit", "8", "--verdict", "approve"]).contains("your own MR"));
    hub.json(&["comment", "add", "a.rs", "2", "Hm", "--mr", "8"]);
    let sent = hub.json(&["review", "submit", "8"]);
    let card = sent["id"].as_str().unwrap();
    // 沒寫總評也看得到會送出什麼
    assert_eq!(hub.json(&["approval", "show", card])["content"]["body"], "1 comment on the code.");

    hub.save("a.rs", &numbered(30, &[1, 2]), "more");
    let second = hub.push("refs/pull/8/head");
    hub.answer(8, &second, &fork, &talk);
    assert!(hub.refused(&["approval", "approve", card]).contains("newer commits"));
    assert!(hub.posted().is_none());
    // 失敗的卡片可以再試，所以意見還鎖著；移除卡片才放開
    assert_eq!(hub.states("8"), ["sent"]);
    hub.json(&["approval", "rm", card]);
    assert_eq!(hub.states("8"), ["open"]);

    // 更新之後只有改過的檔案要再看一次；意見跟著程式碼走
    assert_eq!(hub.json(&["review", "open", "8"])["head"], second);
    let files = hub.json(&["review", "show", "8"])["files"].clone();
    assert_eq!((&files[0]["viewed"], &files[1]["viewed"]), (&false.into(), &true.into()));
    let again = hub.json(&["review", "submit", "8"]);
    hub.json(&["approval", "approve", again["id"].as_str().unwrap()]);
    let posted = hub.posted().unwrap();
    assert_eq!((&posted["commit_id"], &posted["comments"][0]["line"]), (&second.into(), &2.into()));
}

/// 自己的留言改好了先等核可；在網站上又改過的不蓋掉
#[test]
fn an_own_comment_is_changed_only_after_approval() {
    let hub = Hub::new();
    let head = hub.others();
    let note = |id: u64, mine: bool, body: &str| {
        json!({ "databaseId": id, "viewerDidAuthor": mine, "body": body,
        "author": { "login": "lin" }, "url": "https://x/1" })
    };
    let talk = json!({ "reviewThreads": { "nodes": [{ "isResolved": false, "path": "a.rs", "line": 2,
        "comments": { "nodes": [note(5, false, "Why?"), note(6, true, "Becuase")] } }] } });
    hub.answer(7, &head, &json!({}), &talk);
    hub.json(&["review", "open", "7"]);
    let edit = |id: &str, body: &str| ["review", "edit-comment", "7", id, "--body", body].map(str::to_owned);
    let refused = |id: &str, body: &str| hub.refused(&edit(id, body).each_ref().map(String::as_str));
    assert!(refused("line:5", "No").contains("Only your own"));
    assert!(refused("line:6", "Becuase").contains("Nothing changed"));
    assert!(refused("line:9", "x").contains("No comment"));
    let card = hub.json(&edit("line:6", "Because").each_ref().map(String::as_str))["id"].as_str().unwrap().to_owned();
    assert!(refused("line:6", "again").contains("already waiting"));

    fs::write(hub.file("comment-6"), json!({ "body": "Changed elsewhere" }).to_string()).unwrap();
    assert!(hub.refused(&["approval", "approve", &card]).contains("changed on the website"));
    assert_eq!(hub.posted(), None);
    // 網站自己把換行改成 CRLF 不算改過
    fs::write(hub.file("comment-6"), json!({ "body": "Becuase\r\n" }).to_string()).unwrap();
    hub.json(&["approval", "approve", &card]);
    assert_eq!(hub.posted(), Some(json!({ "body": "Because" })));
    let shown = hub.json(&["review", "show", "7"]);
    assert_eq!(shown["comments"][0]["notes"][1]["body"], "Because", "the page here follows without asking again");
}

#[test]
fn a_merged_mr_can_be_looked_at_after_its_branches_are_gone() {
    let hub = Hub::new();
    let base = hub.push("refs/heads/release");
    hub.save("a.rs", &numbered(30, &[2]), "faster");
    let head = hub.push("refs/pull/9/head");
    let delete = [hub.bare.to_str().unwrap(), ":refs/heads/release"];
    hub.git(&[&["push", "-q"], &delete[..]].concat());
    let merged = json!({ "state": "MERGED", "baseRefName": "release", "baseRefOid": base });
    hub.answer(9, &head, &merged, &json!({}));
    hub.json(&["review", "open", "9"]);
    let shown = hub.json(&["review", "show", "9"]);
    assert_eq!((&shown["start"], shown["files"].as_array().unwrap().len()), (&base.into(), 1));
    assert!(hub.refused(&["review", "submit", "9", "--body", "late"]).contains("no longer open"));
}

/// 在自己的分支上寫的意見：對照推上去的那一版放進同一種卡片，抓下來的用完就刪
#[test]
fn comments_on_the_own_branch_become_one_review_of_the_pushed_version() {
    let hub = Hub::new();
    hub.push("refs/heads/main");
    hub.git(&["checkout", "-q", "-b", "faster"]);
    hub.save("a.rs", &numbered(30, &[2]), "faster");
    let head = hub.push("refs/pull/7/head");
    hub.answer(7, &head, &json!({}), &json!({ "viewerDidAuthor": true }));
    // 本機又多了一行，還沒推
    fs::write(hub.work.join("a.rs"), format!("local\n{}", numbered(30, &[2]))).unwrap();
    for (line, text) in [("3", "why two"), ("1", "not pushed")] {
        hub.json(&["comment", "add", "a.rs", line, text]);
    }
    hub.json(&["comment", "review"]);
    let waiting = hub.json(&["approval", "list"]);
    assert_eq!((waiting.as_array().unwrap().len(), &waiting[0]["kind"]), (1, &"github:submit-review".into()));
    let content = &waiting[0]["content"];
    assert_eq!((&content["commit"], &content["target"]), (&head.into(), &"7".into()));
    assert_eq!(content["comments"].as_array().unwrap().len(), 1);
    assert_eq!((&content["comments"][0]["line"], &content["comments"][0]["body"]), (&2.into(), &"why two".into()));
    assert!(content["body"].as_str().unwrap().contains("```\nlocal\n```\n\nnot pushed"), "{content}");
    let all = hub.json(&["comment", "list"]);
    assert!(all.as_array().unwrap().iter().all(|one| one["state"] == "sent"), "{all}");
    assert_eq!(hub.git(&["for-each-ref", "refs/agent-management-mr"]), "");
    // 正在 review 同一個 MR 的話留著
    hub.json(&["approval", "rm", waiting[0]["id"].as_str().unwrap()]);
    hub.json(&["review", "open", "7"]);
    hub.json(&["comment", "review"]);
    assert_ne!(hub.git(&["for-each-ref", "refs/agent-management-mr"]), "");
}
