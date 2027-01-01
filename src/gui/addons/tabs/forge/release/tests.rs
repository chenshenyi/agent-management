//! 清單與頁走一遍：查到的先放好，不連網，只看到確認框為止。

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
use crate::actions::remote::tracker::Change;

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

/// v1 之後還有兩個 commit 的 repo，與查好清單的頁
fn page(top: &Path) -> Page {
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
    shelf.0.refresh(&(top.clone(), Forge::GitHub), false, || Ok(vec![made()]));
    while shelf.found(&top, Forge::GitHub).0 {
        thread::sleep(Duration::from_millis(5));
    }
    Page::new(Context::at(&top), shelf)
}

fn ask(page: &mut Page, top: &Path, action: &str, input: &str) -> Response {
    let query = Query {
        directory: Some(top.to_path_buf()),
        action: Some(action.to_owned()),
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
    assert_eq!((shown.lower[1].text.as_str(), shown.lower[1].detail.as_str()), ("app.zip", "2 KB"));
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
}

#[test]
fn a_title_is_made_up_from_the_tag() {
    let Change::Release { tag, title, .. } = Change::release(" v2 ", " ", String::new(), false, String::new()) else {
        panic!("not a release");
    };
    assert_eq!((tag.as_str(), title.as_str()), ("v2", "v2"));
}
