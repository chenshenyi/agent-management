//! Git 分頁的「跟父分支比」走一遍：收著時標題就有檔案數，展開、點檔案、一次看全部。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use slint::{ComponentHandle as _, Model as _};

use crate::gui::addons;
use crate::gui::flow_tests::{Stage, git};
use crate::gui::ui::{DialogKind, Dialogs};

fn texts(stage: &Stage) -> Vec<String> {
    stage.page().get_external_lower().iter().map(|one| one.text.to_string()).collect()
}

fn pick(stage: &Stage, id: &str, action: Option<&str>) {
    addons::tab::refresh(&stage.gui, Some(id.to_owned()), action.map(str::to_owned));
    stage.settled();
}

#[test]
fn what_a_branch_changed_is_opened_in_the_middle() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    git(&folder, &["branch", "-M", "main"]);
    git(&folder, &["checkout", "-qb", "work"]);
    fs::write(folder.join("new.txt"), "fresh\n").unwrap();
    fs::write(folder.join("other.txt"), "other\n").unwrap();
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-qm", "two"]);
    stage.open(&folder, "git");
    let title = "Compared with main (2 files)";
    // 差異在背景算；測試沒有事件迴圈，要自己再問一次
    stage.wait("the comparison", |stage| {
        if stage.gui.addons.tab.idle() {
            addons::tab::refresh(&stage.gui, None, None);
        }
        texts(stage).iter().any(|text| text == title)
    });
    assert!(!texts(&stage).iter().any(|text| text == "new.txt"), "folded at first");

    pick(&stage, "h:compare", None);
    assert!(texts(&stage).iter().any(|text| text == "new.txt"), "{:?}", texts(&stage));
    let rows = stage.page().get_external_lower();
    let id = rows.iter().find(|one| one.text == "new.txt").unwrap().id.to_string();
    pick(&stage, &id, None);
    stage.wait("the file", |stage| stage.lines().iter().any(|line| line.contains("fresh")));
    assert!(!stage.lines().iter().any(|line| line.contains("other")), "only that file");

    pick(&stage, "h:compare", Some("compare-all"));
    stage.wait("both files", |stage| stage.lines().iter().any(|line| line.contains("other")));
}

/// 跟父分支 `main` 各多一個 commit 的 `work`；claude 換成什麼對話都沒開著的腳本
fn behind(stage: &Stage) -> PathBuf {
    let program = stage.folder("tools").join("claude-fake");
    fs::write(&program, "#!/bin/sh\necho '[]'\n").unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    let file = stage.gui.context.borrow().local.config_file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
    let folder = stage.repository("shop");
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(&folder, &["config", key, value]);
    }
    git(&folder, &["branch", "-M", "main"]);
    git(&folder, &["checkout", "-qb", "work"]);
    git(&folder, &["commit", "-qm", "mine", "--allow-empty"]);
    git(&folder, &["checkout", "-q", "main"]);
    git(&folder, &["commit", "-qm", "theirs", "--allow-empty"]);
    git(&folder, &["checkout", "-q", "work"]);
    folder
}

fn history(folder: &Path) -> String {
    let output = Command::new("git").args(["log", "--format=%s"]).current_dir(folder).output().unwrap();
    String::from_utf8_lossy(&output.stdout).replace('\n', " ")
}

fn confirm(stage: &Stage, folder: &Path) {
    stage.wait("the question", |stage| stage.window.global::<Dialogs<'_>>().get_kind() == DialogKind::Confirm);
    let dialogs = stage.window.global::<Dialogs<'_>>();
    assert!(dialogs.get_confirm_body().contains("1 commit behind main"), "{}", dialogs.get_confirm_body());
    assert_eq!(history(folder), "mine start ", "nothing happens before confirming");
    dialogs.invoke_confirm_action();
    stage.wait("the rebase", |_| history(folder) == "mine theirs start ");
}

#[test]
fn a_branch_that_is_behind_can_be_restacked_from_the_tab() {
    let stage = Stage::new();
    let folder = behind(&stage);
    stage.open(&folder, "git");
    // 自己沒有改任何檔案也要列出來
    stage.wait("the comparison", |stage| {
        if stage.gui.addons.tab.idle() {
            addons::tab::refresh(&stage.gui, None, None);
        }
        texts(stage).iter().any(|text| text == "Compared with main (0 files), behind 1 commit")
    });
    let rows = stage.page().get_external_lower();
    let header = rows.iter().find(|one| one.text.starts_with("Compared with")).unwrap();
    assert!(header.buttons.iter().any(|one| one.id == "restack" && one.icon == "refresh"));
    pick(&stage, "h:compare", Some("restack"));
    confirm(&stage, &folder);
}

#[test]
fn a_worktree_row_offers_to_restack() {
    let stage = Stage::new();
    let folder = behind(&stage);
    stage.window.invoke_row_action(format!("dir:{}", folder.display()).into(), "restack".into());
    confirm(&stage, &folder);
}
