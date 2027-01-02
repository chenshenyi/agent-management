//! 查到的先放好，送出的是假的：不連網，也不開瀏覽器。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use am_forge::Forge;
use am_forge::inbox::{Kind, Notice};
use am_plugin::{Method, Plugin as _, Query, Response};

use super::{Inbox, hold};
use crate::actions::Context;
use crate::actions::remote::hosting::Server;
use crate::actions::remote::inbox::Sources;

fn notice(id: &str, place: &str, kind: Kind, number: u64, reason: &str) -> Notice {
    let page = if kind == Kind::Request { "pull" } else { "issues" };
    Notice {
        forge: Forge::GitHub,
        host: "github.com".to_owned(),
        id: id.to_owned(),
        place: place.to_owned(),
        kind,
        reference: format!("#{number}"),
        title: format!("title {id}"),
        url: format!("https://github.com/{place}/{page}/{number}"),
        reason: reason.to_owned(),
        at: format!("2026-12-30T00:00:0{id}Z"),
    }
}

fn repository(root: &Path, name: &str, remotes: &[(&str, &str)]) -> PathBuf {
    let top = root.join(name);
    let git = |arguments: &[&str]| {
        assert!(Command::new("git").args(arguments).status().unwrap().success(), "{arguments:?}");
    };
    git(&["init", "--quiet", top.to_str().unwrap()]);
    for (remote, url) in remotes {
        git(&["-C", top.to_str().unwrap(), "remote", "add", remote, url]);
    }
    top
}

fn stage(root: &Path, repositories: Vec<PathBuf>, all: Vec<Notice>) -> Inbox {
    let mut tab = Inbox::new(Context::at(root));
    tab.sender = |_, one| if one.id == "2" { Err("offline".to_owned()) } else { Ok(()) };
    let server = Server { forge: Forge::GitHub, host: "github.com".to_owned(), guessed: false };
    tab.notices.put(server.clone(), Ok(all));
    tab.sources.put((), Ok(Sources { servers: vec![server], repositories }));
    tab
}

fn ask(tab: &mut Inbox, action: &str, item: &str, input: &str) -> Response {
    let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    let query = Query { action: some(action), item: some(item), input: some(input), ..Query::default() };
    tab.call(Method::Tab, &query).unwrap()
}

fn texts(shown: &Response) -> Vec<&str> {
    shown.rows.iter().map(|row| row.text.as_str()).collect()
}

/// 送完之後畫面上的
fn settled(tab: &mut Inbox) -> Response {
    while hold(&tab.hands).sending > 0 {
        thread::sleep(Duration::from_millis(5));
    }
    ask(tab, "", "", "")
}

fn three() -> Vec<Notice> {
    vec![
        notice("3", "o/a", Kind::Issue, 1, "subscribed"),
        notice("2", "o/b", Kind::Request, 7, "review_requested"),
        notice("1", "o/a", Kind::Issue, 4, "mention"),
    ]
}

#[test]
fn notifications_are_grouped_by_repo_and_can_be_narrowed() {
    let root = tempfile::tempdir().unwrap();
    let mut tab = stage(root.path(), Vec::new(), three());
    let shown = ask(&mut tab, "", "", "");
    assert_eq!(texts(&shown), ["o/a", "#1 title 3", "#4 title 1", "o/b", "#7 title 2"]);
    assert!(shown.rows[4].detail.starts_with("Waiting for your review · "), "{}", shown.rows[4].detail);
    let chips: Vec<_> = shown.filters.iter().map(|one| (one.title.as_str(), one.checked)).collect();
    assert_eq!(chips, [("All 3", true), ("For you 2", false)]);
    assert_eq!(texts(&ask(&mut tab, "directed", "", "")), ["o/b", "#7 title 2", "o/a", "#4 title 1"]);
    assert_eq!(texts(&ask(&mut tab, "set:find", "", "REVIEW")), ["o/b", "#7 title 2"]);
    assert_eq!(ask(&mut tab, "set:find", "", "zzz").lines, ["Nothing matches."]);
    ask(&mut tab, "set:find", "", "");
    assert_eq!(texts(&ask(&mut tab, "", "repo:github.com/o/a", "")), ["o/b", "#7 title 2", "o/a"]);
}

#[test]
fn a_read_one_is_gone_at_once_and_comes_back_when_it_was_not_sent() {
    let root = tempfile::tempdir().unwrap();
    let mut tab = stage(root.path(), Vec::new(), three());
    assert_eq!(texts(&ask(&mut tab, "read", "notice:github.com:1", "")).len(), 4, "gone before it is sent");
    assert_eq!(texts(&settled(&mut tab)).len(), 4);
    // 第一個沒送成：它跟後面的都放回來，說明原因
    let asked = ask(&mut tab, "read-all", "", "").confirm.unwrap();
    assert!(asked.text.starts_with("2 notifications"), "{}", asked.text);
    ask(&mut tab, &asked.action, "", "");
    let failed = settled(&mut tab);
    assert_eq!(texts(&failed), ["o/b", "#7 title 2"], "the newer one was sent first");
    assert_eq!(failed.lines, ["Could not mark it as read: offline"]);
    // 標過的之後又有動靜：再列出來
    let server = tab.sources.found(&()).unwrap().servers.remove(0);
    let again = Notice { at: "2026-12-31T00:00:00Z".to_owned(), ..notice("1", "o/a", Kind::Issue, 4, "mention") };
    tab.notices.put(server, Ok(vec![again]));
    assert_eq!(texts(&ask(&mut tab, "", "", "")), ["o/a", "#4 title 1"]);
}

/// 答應的是確認框裡的那幾則，之後才來的不算
#[test]
fn only_what_was_listed_is_marked() {
    let root = tempfile::tempdir().unwrap();
    let mut tab = stage(root.path(), Vec::new(), vec![notice("1", "o/a", Kind::Issue, 4, "mention")]);
    let asked = ask(&mut tab, "read", "repo:github.com/o/a", "").confirm.unwrap();
    let server = tab.sources.found(&()).unwrap().servers.remove(0);
    tab.notices.put(server, Ok(three()));
    ask(&mut tab, &asked.action, "", "");
    assert_eq!(texts(&settled(&mut tab)), ["o/a", "#1 title 3", "o/b", "#7 title 2"]);
}

#[test]
fn a_notification_opens_in_the_repo_it_is_about() {
    let root = tempfile::tempdir().unwrap();
    let one = repository(root.path(), "one", &[("origin", "git@github.com:o/a.git")]);
    let fork = [("origin", "git@github.com:me/b.git"), ("upstream", "git@github.com:o/b.git")];
    let fork = repository(root.path(), "fork", &fork);
    let tab = stage(root.path(), vec![one.clone(), fork.clone()], Vec::new());
    let opened = |kind: Kind, place: &str, here: &Path| {
        tab.page(&notice("1", place, kind, 4, ""), here).map(|(at, page)| (at, page.action))
    };
    let show = |what: &str| format!("show:{what}");
    // 選著別的 repo：換過去，不在這裡查同一個號碼
    assert_eq!(opened(Kind::Issue, "o/a", &fork), Some((one.clone(), show("4"))));
    assert_eq!(opened(Kind::Issue, "o/a", &one), Some((one.clone(), show("4"))));
    // 只是 `upstream`：issue 分頁看的是自己的 fork，號碼是另一個 issue
    assert_eq!(opened(Kind::Issue, "o/b", &one), None);
    assert_eq!(opened(Kind::Request, "o/b", &one), Some((fork, show("https://github.com/o/b/pull/4"))));
    assert_eq!(opened(Kind::Request, "o/c", &one), None);
    assert_eq!(opened(Kind::Commit, "o/a", &one), None);
}
