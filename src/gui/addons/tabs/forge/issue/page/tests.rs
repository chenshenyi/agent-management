//! 頁上的操作走一遍：查到的東西先放好，不連網，只看到確認框為止。

use std::path::Path;
use std::thread;
use std::time::Duration;

use am_forge::Forge;
use am_forge::tracker::issue::{Detail, Note, Ticket};
use am_plugin::{Query, Response};

use super::{Page, Shelf};
use crate::actions::Context;
use crate::actions::remote::tracker::Change;
use crate::gui::addons::tabs::forge::send::Done;

fn example() -> Detail {
    Detail {
        ticket: Ticket {
            reference: "#4".into(),
            number: 4,
            title: "Crash".into(),
            url: "https://github.com/o/r/issues/4".into(),
            open: true,
            labels: vec!["bug".into()],
            author: "lin".into(),
            ..Ticket::default()
        },
        body: "Steps <!-- template -->".into(),
        comments: vec![Note { author: "mei".into(), body: "Same here".into(), at: "2026-01-01T00:00:00Z".into() }],
    }
}

/// 在看 #4、已經讀好的頁
fn reading(root: &Path) -> Page {
    let shelf = Shelf::default();
    let key = Shelf::detail_key(root, Forge::GitHub, 4);
    shelf.details.refresh(&key, false, || Ok(example()));
    while shelf.details.known(&key).0 {
        thread::sleep(Duration::from_millis(5));
    }
    let mut page = Page::new(Context::at(root), shelf);
    page.reading = Some((root.to_path_buf(), Forge::GitHub, 4));
    page
}

fn ask(page: &mut Page, action: &str, item: &str, input: &str) -> Response {
    let text = |one: &str| Some(one.to_owned());
    let query = Query { action: text(action), item: text(item), input: text(input), ..Query::default() };
    let which = page.reading.clone().unwrap();
    let mut response = Response::default();
    page.act(&which, &query, &mut response);
    page.show(&which, &mut response);
    response
}

#[test]
fn shows_the_description_the_comments_and_what_can_be_changed() {
    let root = tempfile::tempdir().unwrap();
    let mut page = reading(root.path());
    let shown = ask(&mut page, "set:nothing", "", "");
    assert_eq!(shown.summary, "#4 Crash");
    let left: Vec<(&str, &str)> = shown.rows.iter().map(|row| (row.label.as_str(), row.body.as_str())).collect();
    assert_eq!(left, [("lin", "Steps"), ("", ""), ("mei", "Same here"), ("", "")]);
    let right: Vec<&str> = shown.lower.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(right, ["Assignees", "None", "Labels", "bug", "Milestone", "None"]);
    assert_eq!(shown.footer, []);
}

#[test]
fn a_comment_is_sent_only_after_the_question_and_then_the_box_is_empty() {
    let root = tempfile::tempdir().unwrap();
    let mut page = reading(root.path());
    assert_eq!(ask(&mut page, "comment", "", "").message, "Write the comment first");
    ask(&mut page, "set:comment:9/0", "", "for another issue");
    ask(&mut page, "set:comment:4/0", "", "Fixed in main");
    let asked = ask(&mut page, "close", "", "").confirm.unwrap();
    assert_eq!(asked.text, "#4 Crash\nhttps://github.com/o/r/issues/4\n\nFixed in main");
    assert!(!asked.safe);
    assert!(ask(&mut page, "comment", "", "").confirm.unwrap().safe);
    let done = |problem: Option<&str>| Done {
        directory: root.path().to_path_buf(),
        sent: Some(Change::Comment { number: 4, body: "Fixed in main".into() }),
        problem: problem.map(str::to_owned),
        ..Done::default()
    };
    page.sender.finish(done(Some("offline")));
    assert_eq!(page.settle(), "offline");
    let box_of = |now: &mut Page| ask(now, "set:nothing", "", "").rows.pop().unwrap().field.unwrap();
    assert_eq!(box_of(&mut page).value, "Fixed in main", "kept when it was not sent");
    page.sender.finish(done(None));
    assert_eq!(page.settle(), "");
    let cleared = box_of(&mut page);
    assert_eq!((cleared.id.as_str(), cleared.value.as_str()), ("comment:4/1", ""));
}

#[test]
fn the_title_the_description_and_the_labels_are_changed_one_by_one() {
    let root = tempfile::tempdir().unwrap();
    let mut page = reading(root.path());
    assert_eq!(ask(&mut page, "rename", "", "").prompt.unwrap().value, "Crash");
    assert!(ask(&mut page, "renamed", "", "Crash ").confirm.is_none());
    assert!(ask(&mut page, "renamed", "", "Crash on start").confirm.unwrap().text.ends_with("title: Crash on start"));

    ask(&mut page, "revise", "description", "");
    assert!(ask(&mut page, "revise-ask", "", "").confirm.is_none());
    ask(&mut page, "set:description:4", "", "New steps");
    assert_eq!(ask(&mut page, "revise-ask", "", "").confirm.unwrap().text, "New steps");
    let Some(Change::Edit { before, body, edit, .. }) = page.sender.asked().cloned() else {
        panic!("not an edit");
    };
    assert_eq!((before.as_str(), body.as_str(), edit.describe), ("Steps <!-- template -->", "New steps", true));

    let editing = ask(&mut page, "edit", "", "");
    assert_eq!(editing.footer.len(), 2);
    ask(&mut page, "toggle", "label:bug", "");
    assert!(ask(&mut page, "save", "", "").confirm.unwrap().text.ends_with("remove labels: bug"));
    assert_eq!(ask(&mut page, "cancel", "", "").footer, []);
}
