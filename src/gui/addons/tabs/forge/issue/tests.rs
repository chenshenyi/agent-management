//! 只看確認框寫了什麼與什麼時候問：不按同意，什麼都不送。清單用塞好的，不問網站。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use am_forge::Forge;
use am_forge::tracker::issue::{Detail, Note, Ticket};
use am_plugin::{Query, Response};

use super::view::{card, thread as shown};
use super::{Draft, Issues, listing_key};
use crate::actions::Context;

fn ticket() -> Ticket {
    Ticket {
        reference: "#4".into(),
        number: 4,
        title: "Crash".into(),
        url: "https://github.com/o/r/issues/4".into(),
        open: true,
        labels: vec!["bug".into()],
        note: "mei".into(),
        updated: "2026-01-01T00:00:00Z".into(),
        ..Ticket::default()
    }
}

/// 在看 #4、清單已經讀好的分頁
fn reading(root: &Path) -> Issues {
    let mut tab = Issues::new(Context::at(root));
    let key = listing_key(root, Forge::GitHub, false);
    tab.lists.refresh(&key, false, || Ok(vec![ticket()]));
    while tab.lists.known(&key).0 {
        thread::sleep(Duration::from_millis(5));
    }
    tab.reading = Some(4);
    tab
}

fn ask(tab: &mut Issues, root: &Path, action: &str, input: &str) -> Response {
    let mut response = Response::default();
    let query = Query { action: Some(action.to_owned()), input: Some(input.to_owned()), ..Query::default() };
    tab.act((root, Forge::GitHub), &query, &mut response);
    response
}

#[test]
fn what_will_be_sent_is_all_in_the_question() {
    let root = tempfile::tempdir().unwrap();
    let mut tab = reading(root.path());
    let empty = ask(&mut tab, root.path(), "comment", "");
    assert_eq!((empty.confirm, empty.message.as_str()), (None, "Write the comment first"));
    // 別的 issue 的欄位晚到的字不算
    ask(&mut tab, root.path(), "set:comment:9", "wrong");
    ask(&mut tab, root.path(), "set:comment:4", "Fixed in main");
    let asked = ask(&mut tab, root.path(), "comment", "").confirm.unwrap();
    assert_eq!(asked.action, "send");
    assert_eq!(asked.text, "#4 Crash\nhttps://github.com/o/r/issues/4\n\nFixed in main");
    assert!(ask(&mut tab, root.path(), "close", "").confirm.unwrap().text.ends_with("Fixed in main"));
    assert!(!ask(&mut tab, root.path(), "reopen", "").confirm.unwrap().text.contains("Fixed"));
    assert!(tab.sender.busy().is_none());
}

#[test]
fn a_new_issue_needs_a_title_and_a_description() {
    let root = tempfile::tempdir().unwrap();
    let mut tab = reading(root.path());
    ask(&mut tab, root.path(), "new", "");
    assert!(ask(&mut tab, root.path(), "create", "").confirm.is_none());
    for (field, text) in [("title", "T"), ("body", "line one\nline two"), ("labels", "bug, ui ,"), ("milestone", "1.0")]
    {
        ask(&mut tab, root.path(), &format!("set:{field}"), text);
    }
    let asked = ask(&mut tab, root.path(), "create", "").confirm.unwrap();
    assert_eq!(asked.text, "T\nlabels: bug, ui\nmilestone: 1.0\n\nline one\nline two");
    ask(&mut tab, root.path(), "cancel", "");
    assert!(tab.draft.is_none());
}

#[test]
fn another_folder_starts_clean_and_the_thread_cannot_be_edited() {
    let mut tab = Issues::new(Context::at(Path::new("/nowhere")));
    tab.arrive(Path::new("/a"));
    tab.read(4);
    tab.comment = "half".into();
    tab.draft = Some(Draft::default());
    tab.arrive(&PathBuf::from("/b"));
    assert!(tab.reading.is_none() && tab.comment.is_empty() && tab.draft.is_none());

    let found = Detail {
        ticket: ticket(),
        body: String::new(),
        comments: vec![Note { author: "lin".into(), body: "x".into() }],
    };
    let thread = shown(&found);
    assert_eq!(thread.comment.place(), "#4 · Open · Crash");
    assert_eq!(thread.comment.notes.len(), 2);
    assert!(thread.comment.notes.iter().all(|one| !one.mine));
    let row = card(&ticket(), Some(4));
    assert_eq!(
        (row.refer.as_str(), row.selected, row.meta.as_str()),
        ("issue:https://github.com/o/r/issues/4", true, "bug · mei")
    );
}
