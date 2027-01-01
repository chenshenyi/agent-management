//! 頁上的操作走一遍：查到的東西先放好，不連網，只看到確認框為止。

use std::path::Path;
use std::time::Instant;

use am_forge::MrState;
use am_forge::address::Address;
use am_forge::board::Entry;
use am_forge::board::feedback::{Comment, Note};
use am_forge::pull::detail::{Detail, Opinion, Reviewer};
use am_forge::pull::talk::Talk;
use am_forge::runs::{Job, Status};
use am_plugin::{Method, Plugin as _, Query, Response};

use super::super::desk::Shelf;
use super::Page;
use crate::actions::Context;
use crate::actions::remote::tracker::{Act, Change};
use crate::gui::addons::tabs::forge::Slot;
use crate::gui::addons::tabs::forge::send::Done;

const URL: &str = "https://github.com/o/r/pull/7";
const LINE: &str = "https://github.com/o/r/pull/7#r1";

fn note(id: &str, author: &str, body: &str, mine: bool) -> Note {
    Note { id: id.to_owned(), author: author.to_owned(), body: body.to_owned(), mine, ..Note::default() }
}

fn talk(url: &str, notes: Vec<Note>) -> Talk {
    Talk { comment: Comment { url: url.to_owned(), notes, ..Comment::default() }, ..Talk::default() }
}

/// 別人開的、開啟中的 MR
pub(in super::super) fn example() -> Detail {
    let on_line = talk(LINE, vec![note("line:1", "lin", "漏了測試", false), note("line:2", "me", "補上了", true)]);
    let settled = talk("https://github.com/o/r/pull/7#r3", vec![note("line:3", "lin", "typo", false)]);
    let named = |reply: &str, one: Talk| Talk { reply: reply.to_owned(), thread: format!("T{reply}"), ..one };
    let reviewer = |name: &str, opinion, removable| Reviewer { name: name.to_owned(), opinion, removable };
    Detail {
        address: Address::parse(URL).unwrap(),
        url: URL.to_owned(),
        title: "Faster".to_owned(),
        body: "Old words <!-- bot -->".to_owned(),
        author: "ana".to_owned(),
        mine: false,
        state: MrState::Open,
        branch: "fast".to_owned(),
        base: "main".to_owned(),
        head: "abcdef0123".to_owned(),
        fork: false,
        updated: String::new(),
        files: 3,
        labels: vec!["bug".to_owned()],
        assignees: vec!["mei".to_owned()],
        milestone: String::new(),
        reviewers: vec![reviewer("lin", Opinion::ChangesRequested, false), reviewer("bo", Opinion::Asked, true)],
        facts: Vec::new(),
        behind: true,
        checks: vec![
            Job { name: "test".to_owned(), status: Status::Failed, url: "https://x/1".to_owned(), ..Job::default() },
            Job { name: "lint".to_owned(), status: Status::Passed, url: "https://x/2".to_owned(), ..Job::default() },
        ],
        closes: vec![Entry { reference: "#4".to_owned(), title: "Slow".to_owned(), ..Entry::default() }],
        talks: vec![
            named("line:1", on_line),
            Talk { resolved: true, ..named("line:3", settled) },
            talk("https://github.com/o/r/pull/7#c9", vec![note("talk:9", "me", "謝謝", true)]),
        ],
        problems: Vec::new(),
    }
}

struct Stage {
    root: tempfile::TempDir,
    page: Page,
}

fn stage(detail: Detail) -> Stage {
    let root = tempfile::tempdir().unwrap();
    let shelf = Shelf::default();
    let found = Slot { at: Some(Instant::now()), found: Some(Ok(detail.clone())), ..Slot::default() };
    shelf.details.lock().insert(detail.address.clone(), found);
    let mut page = Page::new(Context::at(root.path()), shelf);
    page.reading = Some(detail.address);
    Stage { root, page }
}

impl Stage {
    fn ask(&mut self, action: &str, item: &str, input: &str) -> Response {
        let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
        let query = Query {
            directory: Some(self.root.path().to_path_buf()),
            action: some(action),
            item: some(item),
            input: some(input),
            ..Query::default()
        };
        self.page.call(Method::Tab, &query).unwrap()
    }

    /// 打開著的確認框會送什麼
    fn asked(&self) -> Act {
        match self.page.desk.sender.asked() {
            Some(Change::Request { address, title, act }) => {
                assert_eq!((address.to_string().as_str(), title.as_str()), ("github.com/o/r#7", "Faster"));
                act.clone()
            }
            other => panic!("{other:?}"),
        }
    }

    fn sent(&mut self, act: Act) {
        let change = Change::Request { address: Address::parse(URL).unwrap(), title: String::new(), act };
        let directory = self.root.path().to_path_buf();
        self.page.desk.sender.finish(Done { directory, sent: Some(change), problem: None });
    }
}

fn field(shown: &Response, row: &str) -> (String, String) {
    let found = shown.rows.iter().find(|one| one.id == row).and_then(|one| one.field.clone()).unwrap();
    (found.id, found.value)
}

#[test]
fn everything_about_the_mr_is_on_one_page() {
    let mut stage = stage(example());
    let shown = stage.ask("", "", "");
    assert_eq!(shown.summary, "#7 Faster");
    let ids = |all: &[am_plugin::Action]| all.iter().map(|one| one.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&shown.commands), ["approve-ask", "review-open", "merge-open", "changes"]);
    assert_eq!(ids(&shown.more), ["web", "rename", "update-ask", "draft-ask", "close-ask"]);
    // 內文看不到機器人的註解；解決了的收著
    let bodies: Vec<&str> = shown.rows.iter().map(|one| one.body.as_str()).filter(|one| !one.is_empty()).collect();
    assert_eq!(bodies, ["Old words", "漏了測試", "補上了", "謝謝"]);
    assert!(stage.ask("", "show-resolved", "").rows.iter().any(|one| one.body == "typo"));
    let side: Vec<&str> = shown.lower.iter().map(|one| one.text.as_str()).collect();
    for wanted in ["lin", "bo", "mei", "bug", "test", "lint", "#4 Slow", "The target branch has new commits"] {
        assert!(side.contains(&wanted), "{wanted}: {side:?}");
    }
}

#[test]
fn a_reply_goes_to_the_conversation_it_was_written_in() {
    let mut stage = stage(example());
    let last = format!("note:{LINE}/1");
    let (id, _) = field(&stage.ask("reply", &last, ""), "writing");
    assert_eq!(stage.ask("writing-ask", "writing", "").message, "Write the comment first");
    // 別的 MR 或別串晚到的字不算
    stage.ask("set:writing:github.com/o/r#8:reply/line:1", "writing", "錯的");
    stage.ask(&format!("set:{id}"), "writing", " 好 ");
    let confirm = stage.ask("writing-ask", "writing", "").confirm.unwrap();
    assert_eq!(confirm.text, "好");
    let reply = Act::Reply { thread: "line:1".to_owned(), about: "漏了測試".to_owned(), body: "好".to_owned() };
    assert_eq!(stage.asked(), reply);
    stage.sent(reply);
    assert!(stage.ask("", "", "").rows.iter().all(|one| one.id != "writing"));
    stage.ask("resolve", &last, "").confirm.unwrap();
    assert_eq!(stage.asked(), Act::Resolve { thread: "Tline:1".to_owned(), about: "漏了測試".to_owned(), done: true });
}

#[test]
fn only_my_own_words_can_be_changed_and_what_was_there_is_kept_to_compare() {
    let mut stage = stage(example());
    let theirs = stage.ask("revise", &format!("note:{LINE}/0"), "");
    assert!(theirs.rows.iter().all(|one| one.id != "writing"), "someone else's");
    let (id, value) = field(&stage.ask("revise", &format!("note:{LINE}/1"), ""), "writing");
    assert_eq!(value, "補上了");
    assert_eq!(stage.ask("writing-ask", "writing", "").message, "Nothing has been changed yet");
    stage.ask(&format!("set:{id}"), "writing", "補好了");
    stage.ask("writing-ask", "writing", "").confirm.unwrap();
    let wanted =
        Act::Revise { note: "line:2".to_owned(), before: "補上了".to_owned(), body: "補好了".to_owned() };
    assert_eq!(stage.asked(), wanted);
    // 內文的原文連看不到的註解一起留著
    assert_eq!(field(&stage.ask("revise", "description", ""), "writing").1, "Old words <!-- bot -->");
}

#[test]
fn a_comment_is_cleared_only_after_that_one_was_sent() {
    let mut stage = stage(example());
    let (id, _) = field(&stage.ask("", "", ""), "composer");
    stage.ask(&format!("set:{id}"), "composer", "謝謝 ");
    // 寫了字再按關閉：一起留下
    let confirm = stage.ask("close-ask", "composer", "").confirm.unwrap();
    assert!(confirm.text.ends_with("謝謝"), "{}", confirm.text);
    assert_eq!(stage.asked(), Act::Close { comment: "謝謝".to_owned() });
    stage.ask("comment-ask", "composer", "").confirm.unwrap();
    stage.sent(Act::Comment { body: "別的".to_owned() });
    assert_eq!(field(&stage.ask("", "", ""), "composer"), (id.clone(), "謝謝 ".to_owned()));
    stage.sent(Act::Comment { body: "謝謝".to_owned() });
    let (next, value) = field(&stage.ask("", "", ""), "composer");
    assert!(next != id && value.is_empty(), "a new field, so the box is emptied");
    stage.ask(&format!("set:{id}"), "composer", "晚到的");
    assert_eq!(field(&stage.ask("", "", ""), "composer").1, "");
}

#[test]
fn approving_names_the_commit_that_was_seen() {
    let mut stage = stage(example());
    let confirm = stage.ask("approve-ask", "", "").confirm.unwrap();
    assert!(confirm.text.contains("abcdef0"), "{}", confirm.text);
    assert!(matches!(stage.asked(), Act::Review { commit, body, .. } if commit == "abcdef0123" && body.is_empty()));
    stage.ask("renamed", "", "Faster");
    assert!(stage.ask("renamed", "", "Faster").confirm.is_none(), "the same title");
    assert_eq!(stage.ask("renamed", "", "Fast").confirm.unwrap().text, "title: Fast");
    // 一個檢查沒有工作代號就用瀏覽器；這裡只確認不是這個 repo 時不開 log
    assert!(!stage.page.here(Path::new("/nowhere"), &Address::parse(URL).unwrap()));
}
