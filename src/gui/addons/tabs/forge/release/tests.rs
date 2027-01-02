//! 清單與頁走一遍：查到的先放好，不連網，只看到確認框為止。

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use am_forge::Forge;
use am_forge::tracker::release::{Asset, Release};
use am_plugin::{Method, Plugin as _, Query, Response};

use super::page::Page;
use super::{Shelf, row, writes};
use crate::actions::Context;
use crate::actions::remote::tracker::{Change, Onto};
use crate::model::approval::edit::Edit;

fn git(top: &Path, arguments: &[&str]) {
    let mut command = Command::new("git");
    command.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]);
    assert!(command.args(arguments).current_dir(top).status().unwrap().success(), "{arguments:?}");
}

fn made() -> Release {
    Release {
        tag: "v1".into(),
        title: "First".into(),
        body: "It works".into(),
        author: "mei".into(),
        assets: vec![Asset { name: "app.zip".into(), url: "https://x/app.zip".into(), size: Some(2048) }],
        ..Release::default()
    }
}

fn page(top: &Path) -> Page {
    page_with(top, made())
}

/// v1 之後還有兩個 commit 的 repo，與查好清單的頁
fn page_with(top: &Path, one: Release) -> Page {
    git(top, &["init", "--quiet"]);
    git(top, &["remote", "add", "origin", "git@github.com:o/r.git"]);
    for name in ["first", "second", "third"] {
        git(top, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", name]);
        if name == "first" {
            git(top, &["tag", "v1"]);
        }
    }
    let top = top.canonicalize().unwrap();
    let shelf = Shelf::default();
    shelf.0.refresh(&(top.clone(), Forge::GitHub), false, move || Ok(vec![one.clone()]));
    while shelf.found(&top, Forge::GitHub).0 {
        thread::sleep(Duration::from_millis(5));
    }
    Page::new(Context::at(&top), shelf)
}

fn ask(page: &mut Page, top: &Path, action: &str, input: &str) -> Response {
    ask_on(page, top, (action, ""), input)
}

fn ask_on(page: &mut Page, top: &Path, (action, item): (&str, &str), input: &str) -> Response {
    let query = Query {
        directory: Some(top.to_path_buf()),
        action: Some(action.to_owned()),
        item: Some(item.to_owned()),
        input: Some(input.to_owned()),
        ..Query::default()
    };
    page.call(Method::Tab, &query).unwrap()
}

#[test]
fn a_release_shows_its_notes_and_files() {
    let root = tempfile::tempdir().unwrap();
    let mut page = page(root.path());
    let shown = ask(&mut page, root.path(), "show:v1", "");
    assert_eq!((shown.summary.as_str(), shown.rows[0].body.as_str()), ("First", "It works"));
    assert_eq!((shown.rows[2].text.as_str(), shown.rows[2].detail.as_str()), ("app.zip", "2 KB"));
    assert_eq!(ask(&mut page, root.path(), "show:v9", "").lines, ["There is no release v9"]);
}

#[test]
fn a_new_one_starts_from_the_commits_and_is_asked_about_first() {
    let root = tempfile::tempdir().unwrap();
    let mut page = page(root.path());
    let top = root.path();
    // 最新的標籤已經發過：標籤空著
    let form = ask(&mut page, top, &writes("").action, "");
    assert_eq!((form.fields.len(), form.fields[0].value.as_str()), (3, ""));
    assert_eq!(ask(&mut page, top, "publish", "").message, "A release needs a tag");
    ask(&mut page, top, "set:tag/0", "v2");
    assert_eq!(ask(&mut page, top, "publish", "").message, "Write the notes first");
    let listed = ask(&mut page, top, "list", "");
    let notes = listed.rows[0].field.clone().unwrap();
    assert_eq!((notes.id.as_str(), notes.value.as_str()), ("notes/1", "- third\n- second"));
    // 換掉內容之前打的字晚到了，不蓋掉新的
    ask(&mut page, top, "set:notes/0", "late");
    let asked = ask(&mut page, top, "publish", "").confirm.unwrap();
    assert!(asked.safe && asked.text.ends_with("- third\n- second"), "{}", asked.text);
    assert!(asked.warning.contains("no tag v2"), "{}", asked.warning);
    // 已經有的標籤用它自己的 commit，不提醒
    let first = ask(&mut page, top, &writes("v1").action, "");
    assert_eq!(first.fields[0].value, "v1");
    let again = ask(&mut page, top, "publish", "").confirm.unwrap();
    let commit: String = am_git::commit_of(top, "v1").unwrap().chars().take(7).collect();
    assert!(again.warning.is_empty() && again.text.contains(&commit), "{again:?}");
}

#[test]
fn what_is_not_final_says_so() {
    let detail = |draft, prerelease| row(&Release { draft, prerelease, ..made() });
    assert_eq!(detail(true, false).detail, "Draft");
    assert_eq!(detail(false, true).detail, "Pre-release");
    assert_eq!((detail(false, false).text.as_str(), detail(false, false).refer.as_str()), ("v1 First", "release:v1"));
    assert_eq!(detail(true, false).refer, "");
    assert_eq!(row(&Release { title: "1".into(), ..made() }).text, "v1");
}

#[test]
fn a_title_is_made_up_from_the_tag() {
    let Change::Release { tag, title, .. } = Change::release(" v2 ", " ", String::new(), false, String::new()) else {
        panic!("not a release");
    };
    assert_eq!((tag.as_str(), title.as_str()), ("v2", "v2"));
}

#[test]
fn the_notes_and_the_title_can_be_changed() {
    let root = tempfile::tempdir().unwrap();
    let (mut page, top) = (page(root.path()), root.path());
    ask(&mut page, top, "show:v1", "");
    let field = ask(&mut page, top, "revise", "").rows[0].field.clone().unwrap();
    assert_eq!(field.value, "It works");
    assert_eq!(ask(&mut page, top, "revise-ask", "").message, "Nothing has been changed yet");
    // 別的 release 或上一次改的框晚到的字不算
    for (late, text) in [("set:notes:1:v0", "late"), ("set:notes:0:v1", "late")] {
        ask(&mut page, top, late, text);
    }
    ask(&mut page, top, &format!("set:{}", field.id), "It really works");
    // 看別的再回來還在
    ask(&mut page, top, "show:v9", "");
    let kept = ask(&mut page, top, "show:v1", "");
    assert_eq!(kept.rows[0].field.as_ref().unwrap().value, "It really works");
    let asked = ask(&mut page, top, "revise-ask", "").confirm.unwrap();
    assert!(asked.safe && asked.text == "It really works", "{asked:?}");
    let change = Change::OnRelease {
        tag: "v1".into(),
        title: "First".into(),
        act: Onto::Edit {
            edit: Box::new(Edit { describe: true, ..Edit::default() }),
            body: "It really works".into(),
            before: "It works".into(),
        },
    };
    assert_eq!(page.asked(), Some(&change));
    assert!(ask(&mut page, top, "revise-cancel", "").rows[0].field.is_none());
    let prompt = ask(&mut page, top, "rename", "").prompt.unwrap();
    assert_eq!((prompt.value.as_str(), prompt.item.as_str()), ("First", "v1"));
    assert!(ask_on(&mut page, top, ("renamed", "v1"), " First ").confirm.is_none());
    assert!(ask_on(&mut page, top, ("renamed", "v0"), "Other").confirm.is_none());
    assert!(ask_on(&mut page, top, ("renamed", "v1"), "Other").confirm.unwrap().text.contains("title: Other"));
}

#[test]
fn files_are_shown_in_full_before_they_are_uploaded() {
    let root = tempfile::tempdir().unwrap();
    let (mut page, top) = (page(root.path()), root.path());
    ask(&mut page, top, "show:v1", "");
    assert_eq!(ask(&mut page, top, "upload", "").files.unwrap().item, "v1");
    let picked = |name: &str| {
        let file = top.canonicalize().unwrap().join(name);
        fs::write(&file, "x").unwrap();
        (serde_json::to_string(&[&file]).unwrap(), file)
    };
    let (typed, file) = picked("new.zip");
    let asked = ask_on(&mut page, top, ("picked", "v1"), &typed).confirm.unwrap();
    assert!(asked.text.contains(&format!("{}  1 B", file.display())), "{}", asked.text);
    let same = ask_on(&mut page, top, ("picked", "v1"), &picked("app.zip").0);
    assert!(same.confirm.is_none() && same.message.contains("app.zip"), "{}", same.message);
}

#[test]
fn deleting_says_what_is_lost_and_only_a_draft_can_be_published() {
    let (root, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut published, top) = (page(root.path()), root.path());
    assert_eq!(ask(&mut published, top, "show:v1", "").commands, []);
    assert!(ask(&mut published, top, "publish-draft", "").confirm.is_none());
    let lost = ask(&mut published, top, "delete", "").confirm.unwrap();
    assert!(!lost.safe && lost.text.contains("The tag v1 stays."), "{lost:?}");
    let (mut draft, place) = (page_with(other.path(), Release { draft: true, ..made() }), other.path());
    assert_eq!(ask(&mut draft, place, "show:v1", "").commands[0].id, "publish-draft");
    let asked = ask(&mut draft, place, "publish-draft", "").confirm.unwrap();
    assert!(asked.safe && asked.text.ends_with("It works"), "{asked:?}");
    // 草稿的標籤還不存在
    assert!(!ask(&mut draft, place, "delete", "").confirm.unwrap().text.contains("stays"));
}

#[test]
fn a_deleted_one_is_no_longer_shown() {
    let root = tempfile::tempdir().unwrap();
    let (mut page, top) = (page(root.path()), root.path());
    ask(&mut page, top, "show:v1", "");
    let sent = Change::OnRelease { tag: "v1".into(), title: "First".into(), act: Onto::Delete };
    page.finish(top.canonicalize().unwrap(), sent);
    let after = ask(&mut page, top, "", "");
    assert!(after.rows.is_empty() && after.commands.is_empty() && after.summary.is_empty(), "{after:?}");
}
