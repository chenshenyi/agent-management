use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _};

use super::super::super::chrome::said;
use super::super::super::flow_tests::Stage;
use super::super::super::layout_tests::find::{labelled, press};
use super::super::super::ui::{DialogKind, Dialogs, PastList};
use crate::actions::session::past;
use crate::model::session::Mode;
use crate::model::session::claude;
use am_chat::transcripts;
use am_core::problem::{Outcome, Problem};

fn id(number: usize) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

fn fake_trash(path: &Path) -> Outcome {
    fs::rename(path, PathBuf::from(format!("{}.trashed", path.display())))
        .map_err(|error| Problem::io("trash", path, &error))
}

/// 一個資料夾有 `talks` 段對話（編號大的比較新）；claude 與垃圾桶都是假的
fn shop(talks: usize) -> (Stage, PathBuf) {
    let stage = Stage::new();
    let work = stage.repository("shop");
    let program = stage.folder("fake").join("claude");
    fs::write(&program, "#!/bin/sh\necho '[]'\n").unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    let mut context = stage.gui.context.borrow().clone();
    let file = context.local.config_file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
    context.refresh();
    let config = claude::config_directory(&context.local.home);
    // 不能寫到真的 `~/.claude`
    assert_eq!(config, context.local.home.join(".claude"));
    let folder = config.join("projects").join(transcripts::folder_name(&work));
    fs::create_dir_all(&folder).unwrap();
    for number in 1..=talks {
        let line =
            serde_json::json!({ "type": "user", "cwd": work, "message": { "content": format!("talk {number}") } });
        let record = folder.join(format!("{}.jsonl", id(number)));
        fs::write(&record, format!("{line}\n")).unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + u64::try_from(number).unwrap());
        File::options().write(true).open(record).unwrap().set_modified(at).unwrap();
    }
    stage.gui.context.replace(context);
    stage.gui.history.borrow_mut().trash = fake_trash;
    // 捲出畫面的元件找不到，視窗拉高到全部放得下
    stage.window.window().set_size(slint::LogicalSize::new(1200.0, 2400.0));
    stage.gui.select_now(&format!("dir:{}", work.display()));
    (stage, work)
}

fn rows(stage: &Stage, count: usize) {
    stage.wait("the past sessions", |stage| {
        stage.gui.show_frame();
        stage.page().get_past().row_count() == count
    });
}

fn kind(stage: &Stage) -> DialogKind {
    stage.window.global::<Dialogs<'_>>().get_kind()
}

fn said(stage: &Stage) -> [String; 3] {
    let dialogs = stage.window.global::<Dialogs<'_>>();
    [dialogs.get_confirm_body(), dialogs.get_confirm_warning(), dialogs.get_confirm_label()].map(Into::into)
}

#[test]
fn more_can_be_listed_and_several_deleted_together() {
    let (stage, _) = shop(25);
    rows(&stage, 20);
    press(&stage.window, "Show more");
    rows(&stage, 25);
    assert!(labelled(&stage.window, "Show more").is_empty());

    press(&stage.window, "Select");
    let list = stage.window.global::<PastList<'_>>();
    // 按一下加一段，Shift 選到那裡
    list.invoke_choose(0, false, false);
    list.invoke_choose(6, false, true);
    list.invoke_choose(3, true, false);
    assert_eq!(list.get_count(), 6);
    press(&stage.window, "Delete");
    stage.wait("the confirmation", |stage| kind(stage) == DialogKind::Confirm);
    let [body, warning, label] = said(&stage);
    assert!(body.contains("these 6") && body.contains("“talk 25”") && body.contains("and 1 more"), "{body}");
    assert_eq!((warning.as_str(), label.as_str()), ("", "Move to Trash"));

    stage.window.global::<Dialogs<'_>>().invoke_confirm_action();
    rows(&stage, 19);
    stage.wait("the dialog to close", |stage| kind(stage) == DialogKind::None);
    assert_eq!(said::text(&stage.window), "Deleted 6");
    assert_eq!(list.get_count(), 0);
}

#[test]
fn a_running_one_is_listed_apart_with_a_button_to_stop_it() {
    let (stage, work) = shop(2);
    rows(&stage, 2);
    let context = stage.gui.context.borrow().clone();
    past::adopt(&context, &work, &id(1), Some("busy one")).unwrap();
    // 只看視窗寫什麼，不按下去：鎖的主人是測試自己
    let _lease = context.store.acquire(&id(1), Mode::Headless).unwrap();
    let delete = ElementHandle::find_by_accessible_label(&stage.window, "Delete “talk 1”").next().unwrap();
    delete.invoke_accessible_default_action();
    stage.wait("the confirmation", |stage| kind(stage) == DialogKind::Confirm);
    let [body, warning, label] = said(&stage);
    assert!(body.contains("snapshots"), "{body}");
    assert!(warning.contains("“busy one”: in the background"), "{warning}");
    assert_eq!(label, "Stop and delete");
}

#[test]
fn removing_from_the_sidebar_keeps_the_conversation() {
    let (stage, work) = shop(1);
    rows(&stage, 1);
    let context = stage.gui.context.borrow().clone();
    past::adopt(&context, &work, &id(1), Some("mine")).unwrap();
    stage.gui.selected.replace(format!("session:{}", id(1)));
    stage.window.invoke_remove();
    stage.wait("the confirmation", |stage| kind(stage) == DialogKind::Confirm);
    assert_eq!(said(&stage)[2], "Remove");
    stage.window.global::<Dialogs<'_>>().invoke_confirm_action();
    stage.wait("the removal", |stage| kind(stage) == DialogKind::None);
    assert!(context.store.get(&id(1)).unwrap().is_none());
    let config = claude::config_directory(&context.local.home);
    assert!(transcripts::record(&config, &work, &id(1)).is_some());
    rows(&stage, 1);
}
