//! 「分支對話」的對話框：新 worktree 可以帶上未 commit 的改動。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use slint::ComponentHandle as _;

use crate::actions::session::create;
use crate::gui::flow_tests::{Stage, git};
use crate::gui::main::events::session_key;
use crate::gui::ui::{Branching, DialogKind, Dialogs};

/// 假的 claude：`--fork-session` 時把原本那段對話複製成新的代號
const FAKE: &str = r#"#!/bin/sh
log="$(dirname "$0")/../home/.claude/projects/x"
case "$1" in --help|--version) exit 0;; agents) echo '[]'; exit 0;; esac
previous=; new=
for one in "$@"; do
  case "$previous" in --session-id) new=$one;; esac
  previous=$one
done
cp "$log"/original.jsonl "$log/$new.jsonl"
echo '{"type":"result","result":"x"}'
"#;

/// 有一段對話的 session，開在 `shop`
fn talk(stage: &Stage) -> (PathBuf, String) {
    let tools = stage.folder("tools");
    let program = tools.join("claude-fake");
    fs::write(&program, FAKE).unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    let context = stage.gui.context.borrow().clone();
    let file = context.local.config_file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
    let folder = stage.repository("shop");
    let session = create(&context, &folder, "talk", "").unwrap();
    let log = context.local.home.join(".claude/projects/x");
    fs::create_dir_all(&log).unwrap();
    let said = "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n";
    fs::write(log.join(format!("{}.jsonl", session.id)), said).unwrap();
    fs::write(log.join("original.jsonl"), said).unwrap();
    (folder, session_key(&session.id))
}

fn open(stage: &Stage, key: &str, files: i32) {
    stage.window.invoke_row_action(key.into(), "branch".into());
    assert_eq!(stage.window.global::<Dialogs<'_>>().get_kind(), DialogKind::Branch);
    stage.wait("the changes", |stage| stage.window.global::<Branching<'_>>().get_changed() == files);
}

#[test]
fn uncommitted_changes_can_go_along_to_the_new_worktree() {
    let stage = Stage::new();
    let (folder, key) = talk(&stage);
    open(&stage, &key, 0);
    fs::write(folder.join("a.txt"), "two\n").unwrap();
    fs::write(folder.join("new.txt"), "new\n").unwrap();
    git(&folder, &["add", "a.txt"]);
    open(&stage, &key, 2);
    let form = stage.window.global::<Branching<'_>>();
    assert!(!form.get_carry(), "off unless asked for");
    form.set_worktree(true);
    form.set_branch("try".into());
    form.set_carry(true);
    form.invoke_create();
    stage.wait("the copy", |stage| stage.window.global::<Dialogs<'_>>().get_kind() == DialogKind::None);
    let context = stage.gui.context.borrow().clone();
    let made = context.store.list().unwrap().into_iter().find(|one| one.directory != folder).unwrap();
    assert_eq!(fs::read_to_string(made.directory.join("new.txt")).unwrap(), "new\n");
    assert_eq!(fs::read_to_string(made.directory.join("a.txt")).unwrap(), "two\n");
}
