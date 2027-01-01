//! 只看確認框寫了什麼與什麼時候問：不按同意，什麼都不送。清單用塞好的，不問網站。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use am_forge::Forge;
use am_forge::tracker::choices::Choices;
use am_forge::tracker::issue::{Detail, Note, Ticket};
use am_plugin::{Query, Response};

use super::edit::{Editing, form};
use super::view::{card, thread as shown};
use super::{Draft, Issues, listing_key};
use crate::actions::Context;
use crate::actions::remote::tracker::Change;
use crate::gui::addons::tabs::forge::send::Done;
use crate::model::approval::edit::Edit;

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
    tab.arrive(Path::new("/a"), Forge::GitHub);
    tab.read(4);
    tab.comment = "half".into();
    tab.draft = Some(Draft::default());
    tab.arrive(&PathBuf::from("/b"), Forge::GitHub);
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

/// 在改 `one`、網站上可以選的已經讀好的分頁
fn editing(root: &Path, one: Ticket) -> Issues {
    let mut tab = Issues::new(Context::at(root));
    let key = listing_key(root, Forge::GitHub, false);
    let names = |all: &[&str]| all.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
    let offered = Choices {
        labels: names(&["bug", "docs", "ui"]),
        people: names(&["lin", "mei"]),
        milestones: names(&["1.0", "2.0"]),
    };
    let (number, listed) = (one.number, one);
    tab.lists.refresh(&key, false, move || Ok(vec![listed]));
    tab.choices.refresh(&key, false, move || Ok(offered));
    while tab.lists.known(&key).0 || tab.choices.known(&key).0 {
        thread::sleep(Duration::from_millis(5));
    }
    tab.reading = Some(number);
    ask(&mut tab, root, "edit", "");
    tab
}

fn tagged() -> Ticket {
    Ticket {
        labels: vec!["bug".into(), "a,b".into()],
        assignees: vec!["mei".into()],
        milestone: "0.9".into(),
        ..ticket()
    }
}

fn tick(tab: &mut Issues, root: &Path, item: &str) {
    let query = Query { action: Some("toggle".to_owned()), item: Some(item.to_owned()), ..Query::default() };
    tab.act((root, Forge::GitHub), &query, &mut Response::default());
}

#[test]
fn saving_says_and_sends_only_what_was_changed() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let mut tab = editing(root, tagged());
    let nothing = ask(&mut tab, root, "save", "");
    assert_eq!((nothing.confirm, nothing.message.as_str()), (None, "Nothing has been changed yet"));
    for item in ["label:bug", "label:ui", "label:docs", "label:docs", "person:lin", "milestone:1.0"] {
        tick(&mut tab, root, item);
    }
    let asked = ask(&mut tab, root, "save", "").confirm.unwrap();
    assert_eq!(asked.title, "Save the changes to #4?");
    assert_eq!(
        asked.text,
        "#4 Crash\nhttps://github.com/o/r/issues/4\n\nadd labels: ui\nremove labels: bug\nassign: lin\nmilestone: 1.0"
    );
    // 換回原本的里程碑不算改；再點一次是拿掉
    tick(&mut tab, root, "milestone:0.9");
    assert!(!ask(&mut tab, root, "save", "").confirm.unwrap().text.contains("milestone"));
    tick(&mut tab, root, "milestone:0.9");
    assert!(ask(&mut tab, root, "save", "").confirm.unwrap().text.ends_with("\nremove from its milestone"));
    assert!(tab.sender.busy().is_none());
    ask(&mut tab, root, "cancel", "");
    assert!(tab.editing.is_none() && tab.reading == Some(4));
}

#[test]
fn the_form_lists_what_the_site_has_and_what_the_issue_already_has() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let mut tab = editing(root, tagged());
    let shown = |now: &mut Issues| {
        let mut response = Response::default();
        assert!(!form(now, (root, Forge::GitHub), false, &mut response));
        let rows = response.rows.into_iter().skip(1);
        rows.map(|row| (row.text, row.checked, row.detail)).collect::<Vec<_>>()
    };
    let row = |text: &str, checked| (text.to_owned(), checked, String::new());
    assert_eq!(
        shown(&mut tab),
        [
            row("Labels", None),
            row("bug", Some(true)),
            ("a,b".to_owned(), None, "Change it on the website".to_owned()),
            row("docs", Some(false)),
            row("ui", Some(false)),
            row("Assignees", None),
            row("mei", Some(true)),
            row("lin", Some(false)),
            row("Milestone", None),
            // 已經關閉的里程碑，網站沒列
            row("0.9", Some(true)),
            row("1.0", Some(false)),
            row("2.0", Some(false)),
        ]
    );
    tick(&mut tab, root, "milestone:2.0");
    ask(&mut tab, root, "set:pick", "0");
    assert_eq!(
        shown(&mut tab),
        [row("Milestone", None), row("0.9", Some(false)), row("1.0", Some(false)), row("2.0", Some(true))]
    );
}

/// 打開之後別人改了：還沒動過就照新的，動過就不換，也不會把別人加的拿掉
#[test]
fn a_change_made_elsewhere_is_kept() {
    let mut opened = Editing::new(&ticket(), Forge::GitHub);
    let root = tempfile::tempdir().unwrap();
    let mut tab = editing(root.path(), ticket());
    opened.follow(&tagged());
    tab.editing = Some(opened);
    assert!(ask(&mut tab, root.path(), "save", "").confirm.is_none());
    tick(&mut tab, root.path(), "label:ui");
    if let Some(half) = &mut tab.editing {
        half.follow(&Ticket { labels: vec!["new".into()], ..tagged() });
    }
    let text = ask(&mut tab, root.path(), "save", "").confirm.unwrap().text;
    assert!(text.ends_with("\n\nadd labels: ui"), "{text}");
}

/// 換到別的 issue、別家網站或開新的，改到一半的都不留
#[test]
fn an_edit_belongs_to_one_issue_on_one_site() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let mut tab = editing(root, ticket());
    tab.arrive(root, Forge::GitHub);
    tab.reading = Some(4);
    ask(&mut tab, root, "edit", "");
    tab.arrive(root, Forge::GitLab);
    assert!(tab.editing.is_none());
    ask(&mut tab, root, "edit", "");
    assert!(tab.editing.is_some());
    tab.read(5);
    assert!(tab.editing.is_none());
    tab.reading = Some(4);
    ask(&mut tab, root, "edit", "");
    ask(&mut tab, root, "new", "");
    assert!(tab.editing.is_none() && tab.draft.is_some());
}

/// 送成了就收起表單；沒送成的留著，可以再試
#[test]
fn the_form_closes_only_when_the_change_was_made() {
    let root = tempfile::tempdir().unwrap();
    let mut tab = editing(root.path(), ticket());
    let done = |problem: Option<&str>, number| Done {
        directory: root.path().to_path_buf(),
        sent: Some(Change::Edit { number, edit: Edit::default() }),
        problem: problem.map(str::to_owned),
    };
    assert_eq!(tab.settle(root.path(), done(Some("no permission"), 4)), "no permission");
    tab.settle(root.path(), done(None, 9));
    assert!(tab.editing.is_some());
    tab.settle(root.path(), done(None, 4));
    assert!(tab.editing.is_none() && tab.open_reading);
}
