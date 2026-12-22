use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use super::{add, clear, edit, list, paragraph, place, relative, remove, resolve, review, send, wording};
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::model::remark::{Remark, State};
use am_forge::Forge;

fn git(directory: &Path, arguments: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let status = Command::new("git").arg("-C").arg(directory).args(who).args(arguments).status().unwrap();
    assert!(status.success(), "{arguments:?}");
}

/// 有一個 commit 的 repo，`a.rs` 是 a、b、c、d 四行
fn project() -> (TempDir, Context, Target) {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(directory.join("src")).unwrap();
    fs::write(directory.join("src/a.rs"), "a\nb\nc\nd\n").unwrap();
    git(&directory, &["init", "-q", "-b", "feat"]);
    git(&directory, &["add", "."]);
    git(&directory, &["commit", "-q", "-m", "first"]);
    let context = Context::at(root.path());
    let target = Target::open(&directory).unwrap();
    (root, context, target)
}

#[test]
fn a_comment_is_kept_edited_resolved_and_cleared() {
    let (_root, context, target) = project();
    let state = |at: usize| list(&context, &target).unwrap()[at].state;
    add(&context, &target, place(&target, "src/a.rs", (2, 3), false).unwrap(), "  ").unwrap_err();
    place(&target, "src/a.rs", (3, 5), false).unwrap_err();
    let one = add(&context, &target, place(&target, "src/a.rs", (2, 3), false).unwrap(), " why? ").unwrap();
    assert_eq!((one.body.as_str(), one.place.label()), ("why?", "src/a.rs:2-3".to_owned()));
    resolve(&context, &target, one.id.get(..4).unwrap(), true).unwrap();
    assert_eq!(state(0), State::Resolved);
    // 內容沒變就不必再送；改了才要
    edit(&context, &target, &one.id, "why?").unwrap();
    assert_eq!(state(0), State::Resolved);
    edit(&context, &target, &one.id, "why not?").unwrap();
    assert_eq!(state(0), State::Open);
    assert_eq!(clear(&context, &target).unwrap(), 0);
    resolve(&context, &target, &one.id, true).unwrap();
    assert_eq!(clear(&context, &target).unwrap(), 1);
    remove(&context, &target, &one.id).unwrap_err();
    assert_eq!(list(&context, &target).unwrap(), []);
}

#[test]
fn the_agent_gets_the_current_line_and_the_code() {
    let (_root, context, target) = project();
    let top = target.top.clone().unwrap();
    let one = add(&context, &target, place(&target, "src/a.rs", (2, 2), false).unwrap(), "rename").unwrap();
    fs::write(top.join("src/a.rs"), "new\nnew\na\nb\nc\n").unwrap();
    assert_eq!(paragraph(&top, &one), "## src/a.rs:4\n\n```\nb\n```\n\nrename");
    fs::write(top.join("src/a.rs"), "gone\n").unwrap();
    assert!(paragraph(&top, &one).starts_with("## src/a.rs:2 (this code has changed"));
    fs::write(top.join("src/a.rs"), "b\nx\nx\nb\n").unwrap();
    assert!(paragraph(&top, &one).starts_with("## src/a.rs:1 (the same code is in several places"));
    // 分不出是哪一處時不留在猜的行上
    git(&top, &["commit", "-qam", "twice"]);
    assert_eq!(wording(&top, Forge::GitHub, "7", Some("HEAD"), &one).line, None);
    git(&top, &["reset", "-q", "--hard", "HEAD~1"]);
    // 刪掉的行取改之前的
    let old = Remark { place: place(&target, "src/a.rs", (3, 3), true).unwrap(), ..one };
    assert!(paragraph(&top, &old).starts_with("## src/a.rs:3 (removed by the change"));
}

#[test]
fn a_review_comment_sits_on_the_pushed_line_or_quotes_the_code() {
    let (_root, context, target) = project();
    let top = target.top.clone().unwrap();
    fs::write(top.join("src/a.rs"), "new\na\nb\nc\nlocal\n").unwrap();
    let there = add(&context, &target, place(&target, "src/a.rs", (3, 4), false).unwrap(), "why").unwrap();
    let local = add(&context, &target, place(&target, "src/a.rs", (5, 5), false).unwrap(), "why").unwrap();
    // 推上去的那一版裡 b、c 是第 2、3 行
    let found = wording(&top, Forge::GitHub, "7", Some("HEAD"), &there);
    assert_eq!((found.file.as_str(), found.line, found.body.as_str()), ("src/a.rs", Some(3), "why"));
    for (forge, one) in [(Forge::GitHub, &local), (Forge::GitLab, &there)] {
        let quoted = wording(&top, forge, "7", Some("HEAD"), one);
        assert_eq!(quoted.line, None);
        assert!(quoted.body.contains(&one.place.label()) && quoted.body.ends_with("why"), "{}", quoted.body);
    }
}

#[test]
fn nothing_is_marked_sent_when_it_was_not() {
    let (_root, context, target) = project();
    send(&context, &target, &[], None).unwrap_err();
    add(&context, &target, place(&target, "src/a.rs", (1, 1), false).unwrap(), "x").unwrap();
    // 沒有這個 session、沒有 MR
    send(&context, &target, &[], Some("nope")).unwrap_err();
    review(&context, &target, &[]).unwrap_err();
    assert_eq!(list(&context, &target).unwrap()[0].state, State::Open);
}

#[test]
fn paths_stay_inside_the_folder() {
    let (root, _context, target) = project();
    let inside = Target::open(&target.directory.join("src")).unwrap();
    assert_eq!(relative(&inside, Path::new("a.rs")).unwrap(), "src/a.rs");
    fs::write(root.path().join("other"), "").unwrap();
    relative(&target, Path::new("../other")).unwrap_err();
}
