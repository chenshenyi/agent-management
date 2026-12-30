//! Git 分頁的「跟父分支比」走一遍：收著時標題就有檔案數，展開、點檔案、一次看全部。

use std::fs;

use slint::Model as _;

use crate::gui::addons;
use crate::gui::flow_tests::{Stage, git};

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
