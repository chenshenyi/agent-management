//! 分頁上的操作走一遍：查到的東西先放好，不連網，只看到確認框為止。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use am_forge::board::{Board, Current, Entry, feedback::Check};
use am_forge::pull::merge::{Merging, Method, Ways};
use am_forge::{Forge, MrState};
use am_plugin::{Query, Response, TabRow};

use super::super::super::Slot;
use super::super::{Requests, rows};
use super::{acting, top_rows};
use crate::actions::Context;

const URL: &str = "https://github.com/o/r/pull/7";

struct Stage {
    _root: tempfile::TempDir,
    directory: PathBuf,
    tab: Requests,
}

fn stage() -> Stage {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("repo");
    let init = Command::new("git").args(["init", "-q", "-b", "main"]).arg(&directory).status().unwrap();
    assert!(init.success());
    let tab = Requests::new(Context::at(root.path()));
    let entry = Entry { reference: "#7".to_owned(), url: URL.to_owned(), ..Entry::default() };
    let current = Current { request: entry.clone(), open: true, ..Current::default() };
    let board = Board { branch: "main".to_owned(), current: Some(current), merged: vec![entry], ..Board::default() };
    let key = tab.key(&directory);
    tab.boards.lock().insert(key, Slot { at: Some(Instant::now()), found: Some(Ok(board)), ..Slot::default() });
    Stage { _root: root, directory, tab }
}

impl Stage {
    fn ask(&mut self, action: &str, item: Option<&str>, input: Option<&str>) -> Response {
        let query = Query {
            action: Some(action.to_owned()),
            item: item.map(str::to_owned),
            input: input.map(str::to_owned),
            ..Query::default()
        };
        let mut response = Response::default();
        acting(&mut self.tab, &self.directory, &query, &mut response);
        response
    }

    /// 打開卡片時背景的查詢會失敗（這裡沒有網站）；等它結束再放進查到的樣子
    fn found(&self, found: Result<Merging, String>) {
        let key = (self.directory.clone(), Forge::GitHub, "7".to_owned());
        let limit = Instant::now() + Duration::from_secs(30);
        while self.tab.details.known(&key).0 {
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(10));
        }
        self.tab.details.lock().insert(key, Slot { at: Some(Instant::now()), found: Some(found), ..Slot::default() });
    }

    fn card(&self) -> Option<TabRow> {
        let mut response = Response::default();
        top_rows(&self.tab, &self.directory, &mut response);
        response.rows.into_iter().next()
    }
}

fn now() -> Merging {
    Merging {
        state: MrState::Open,
        title: "Faster".to_owned(),
        head: "abcdef0123".to_owned(),
        base: "main".to_owned(),
        fork: false,
        ways: Ways { merge: true, squash: true, rebase: false },
        method: Method::Commit,
        squash: false,
        delete: false,
        always_deletes: false,
    }
}

#[test]
fn a_merge_is_chosen_on_the_card_and_confirmed_with_the_commit_seen() {
    let mut stage = stage();
    let item = format!("{}{URL}", rows::REVIEW);
    stage.ask("merge-open", Some(&item), None);
    stage.found(Ok(now()));
    assert_eq!(stage.card().unwrap().choices.len(), 3);
    stage.ask("way:squash", Some("panel"), None);
    stage.ask("delete-branch", Some("panel"), None);
    let asked = stage.ask("merge-ask", Some("panel"), None).confirm.unwrap();
    assert_eq!((asked.action.as_str(), asked.item.as_str()), ("merge-send", "7:abcdef0123:squash:1"));
    stage.ask("panel-close", Some("panel"), None);
    assert!(stage.card().is_none());
    // 按鈕沒有點哪一列：目前分支的
    stage.ask("merge-open", None, None);
    stage.found(Err("HTTP 404".to_owned()));
    let failed = stage.card().unwrap();
    assert_eq!((failed.body.as_str(), failed.buttons.len()), ("HTTP 404", 1));
}

#[test]
fn a_review_needs_words_and_stays_with_its_own_mr() {
    let mut stage = stage();
    stage.ask("review-open", None, None);
    stage.found(Ok(now()));
    let refused = stage.ask("verdict:request-changes", Some("panel"), None);
    assert!(refused.confirm.is_none() && !refused.message.is_empty(), "{refused:?}");
    stage.ask("set:review-body", Some("panel"), Some("漏了測試"));
    let asked = stage.ask("verdict:request-changes", Some("panel"), None).confirm.unwrap();
    assert!(asked.text.contains("漏了測試"));
    assert_eq!(asked.item, "7:abcdef0123");
    let other = stage.ask("review-send:request-changes", Some("8:abcdef0123"), None);
    assert!(other.message.contains("nothing was sent"), "{}", other.message);
    assert!(stage.tab.working.busy().is_none());
}

#[test]
fn what_was_confirmed_is_never_dropped_silently() {
    let mut stage = stage();
    let (send, receive) = mpsc::channel::<()>();
    stage.tab.work(Path::new("/"), "busy", move || {
        let _closed = receive.recv();
        Ok(String::new())
    });
    let said = stage.ask("merge-send", Some("7:abcdef0123:merge:0"), None).message;
    assert!(said.contains("try again"), "{said}");
    drop(send);
}

#[test]
fn what_is_merged_can_be_picked_after_opening_the_list() {
    let mut stage = stage();
    let board = stage.tab.boards.found(&stage.tab.key(&stage.directory)).unwrap();
    assert!(rows(&board, false, None, false).iter().all(|row| row.menu.len() != 2));
    let listed = rows(&board, false, None, true);
    let menu = &listed.last().unwrap().menu;
    assert_eq!(menu.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["pick-ask", "revert-ask"]);
    let asked = stage.ask("pick-ask", Some(URL), None).confirm.unwrap();
    assert_eq!((asked.action.as_str(), asked.item.as_str()), ("pick-send", "7"));
    assert!(asked.text.contains("main"), "{}", asked.text);
}

#[test]
fn a_failed_check_and_an_issue_to_close_open_inside() {
    let stage = stage();
    let run = "https://github.com/o/r/actions/runs/1/job/22";
    let issue = "https://github.com/o/r/issues/4";
    let check = |url: &str, job: &str| Check { name: "test".to_owned(), url: url.to_owned(), job: job.to_owned() };
    let key = stage.tab.key(&stage.directory);
    let mut board = stage.tab.boards.found(&key).unwrap();
    let current = board.current.as_mut().unwrap();
    current.failed = vec![check(run, "22"), check("https://ci.example.com/9", "")];
    current.closes = vec![Entry { reference: "#4".to_owned(), url: issue.to_owned(), ..Entry::default() }];
    stage.tab.boards.lock().insert(key, Slot { at: Some(Instant::now()), found: Some(Ok(board)), ..Slot::default() });
    let click = |url: &str| {
        let mut response = Response::default();
        let taken = stage.tab.inside(&stage.directory, url, &mut response);
        (taken, response.log.map(|one| one.job), response.jump.map(|one| (one.tab, one.action)))
    };
    assert_eq!(click(run), (true, Some(22), None));
    assert_eq!(click(issue), (true, None, Some(("issue".to_owned(), "show:4".to_owned()))));
    // 別的服務的檢查拿不到 log，照舊用瀏覽器
    assert_eq!(click("https://ci.example.com/9"), (false, None, None));
}
