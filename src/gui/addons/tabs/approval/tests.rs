use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use am_plugin::{Method, Plugin as _, Query, Response};
use tempfile::TempDir;

use super::Approvals;
use crate::actions::{Context, approval};
use crate::model::approval::{Content, State};

fn ask(plugin: &mut Approvals, directory: &Path, action: &str, item: &str, input: &str) -> Response {
    let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
    let query = Query {
        directory: Some(directory.to_path_buf()),
        action: given(action),
        item: given(item),
        input: Some(input.to_owned()),
        ..Query::default()
    };
    plugin.call(Method::Tab, &query).unwrap()
}

fn setup(names: &[&str]) -> (TempDir, Context, Vec<PathBuf>) {
    let root = tempfile::tempdir().unwrap();
    let made = names.iter().map(|name| {
        let directory = root.path().join(name);
        fs::create_dir_all(&directory).unwrap();
        fs::canonicalize(directory).unwrap()
    });
    let directories = made.collect();
    let context = Context::at(root.path());
    (root, context, directories)
}

fn propose(context: &Context, directory: &Path, kind: &str, title: &str, body: &str) -> String {
    let wording = Content { title: title.to_owned(), body: body.to_owned(), ..Content::default() };
    approval::add(context, directory, kind, wording, None).unwrap().id
}

#[test]
fn a_card_shows_what_will_be_sent_and_can_be_approved_once() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let mut plugin = Approvals::new(context.clone());
    assert!(ask(&mut plugin, directory, "", "", "").lines[0].contains("Nothing is waiting"));
    let body: String = (1..=20).map(|line| format!("第 {line} 行")).collect::<Vec<_>>().join("\n");
    let id = propose(&context, directory, "acceptance:web", "看一下登入頁", &body);

    let shown = ask(&mut plugin, directory, "", "", "");
    let row = &shown.rows[0];
    assert!(row.card && row.label == "Acceptance · Web" && row.text == "看一下登入頁");
    assert!(row.body.ends_with("第 8 行…") && row.more.contains("20 lines"));
    let buttons: Vec<&str> = row.buttons.iter().map(|one| one.title.as_str()).collect();
    assert_eq!(buttons, ["Approve", "Send back…", "Edit…"]);
    let open = ask(&mut plugin, directory, "", &id, "");
    assert!(open.rows[0].body.contains("第 20 行") && open.rows[0].more == "Show less");

    ask(&mut plugin, directory, "approve", &id, "");
    while ask(&mut plugin, directory, "", "", "").pending {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(approval::get(&context, &id).unwrap().state, State::Done);
    assert_eq!(ask(&mut plugin, directory, "", "", "").rows, []);
    let handled = ask(&mut plugin, directory, "state:handled", "", "");
    assert!(handled.rows[0].status.starts_with("Completed") && handled.rows[0].buttons.is_empty());
    assert_eq!(ask(&mut plugin, directory, "clear", "", "").rows, []);
}

#[test]
fn a_device_acceptance_card_shows_its_pictures_and_opens_on_the_device() {
    let (root, mut context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let shot = root.path().join("shot.png");
    fs::write(&shot, b"\x89PNG\r\n\x1a\nnot really").unwrap();
    let images = vec![shot.display().to_string()];
    let wording = Content { title: "看".to_owned(), body: "x".to_owned(), images, ..Content::default() };
    approval::add(&context, directory, "acceptance:ios", wording, None).unwrap();
    let shown = |current: &Context| {
        let row = ask(&mut Approvals::new(current.clone()), directory, "", "", "").rows.remove(0);
        let ids = |all: &[am_plugin::Action]| all.iter().map(|one| one.id.clone()).collect::<Vec<_>>();
        (row.images.len(), ids(&row.buttons), ids(&row.menu))
    };
    let (pictures, buttons, menu) = shown(&context);
    assert_eq!((pictures, buttons), (1, vec!["approve".to_owned(), "reject".to_owned(), "device".to_owned()]));
    assert_eq!(menu, ["edit", "remove"]);
    // 那個平台移除了就沒有按鈕，圖還在
    context.config.plugins.disabled.push("ios-simulator".to_owned());
    let after = shown(&context);
    assert_eq!((after.0, after.1), (1, vec!["approve".to_owned(), "reject".to_owned(), "edit".to_owned()]));
}

#[test]
fn several_folders_are_grouped_and_can_be_folded() {
    let (root, context, directories) = setup(&["work/a", "work/b/c"]);
    let work = root.path().join("work");
    propose(&context, &directories[0], "proposal:plan", "甲", "x");
    propose(&context, &directories[1], "proposal:plan", "乙", "x");
    let mut plugin = Approvals::new(context);
    let texts = |shown: &Response| shown.rows.iter().map(|one| one.text.clone()).collect::<Vec<_>>();
    let grouped = ask(&mut plugin, &work, "", "", "");
    assert_eq!(texts(&grouped), ["a", "甲", "b/c", "乙"]);
    let folder = grouped.rows[0].id.clone();
    assert_eq!(texts(&ask(&mut plugin, &work, "", &folder, "")), ["a", "b/c", "乙"]);
    // 資料夾自己只有一處：不必多一層
    assert_eq!(texts(&ask(&mut plugin, &directories[0], "", "", "")), ["甲"]);
}

#[test]
fn rewording_and_sending_back_happen_in_a_form() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let id = propose(&context, directory, "proposal:feature", "passed on", "做完要通知");
    let mut plugin = Approvals::new(context.clone());
    let form = ask(&mut plugin, directory, "edit", &id, "");
    let values: Vec<&str> = form.fields.iter().map(|one| one.value.as_str()).collect();
    assert_eq!(values, ["passed on", "做完要通知"]);
    ask(&mut plugin, directory, "set:body", "", "");
    assert!(ask(&mut plugin, directory, "submit-form", "", "").message.contains("Content"));
    ask(&mut plugin, directory, "set:body", "", "失敗也要通知");
    assert_eq!(ask(&mut plugin, directory, "submit-form", "", "").rows[0].body, "失敗也要通知");

    assert!(ask(&mut plugin, directory, "reject", &id, "").lines[0].contains("passed on"));
    ask(&mut plugin, directory, "cancel", "", "");
    ask(&mut plugin, directory, "reject", &id, "");
    ask(&mut plugin, directory, "set:reason", "", "先不用");
    assert_eq!(ask(&mut plugin, directory, "submit-form", "", "").rows, []);
    let item = approval::get(&context, &id).unwrap();
    assert_eq!((item.state, item.note.as_str()), (State::Rejected, "先不用"));
    assert!(ask(&mut plugin, directory, "nonsense", "", "").message.contains("Unknown"));
}

#[test]
fn what_is_hard_to_take_back_is_asked_again() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    assert!(init(directory));
    let wording = Content { target: "7".to_owned(), ..Content::default() };
    let id = approval::add(&context, directory, "github:pr-close", wording, None).unwrap().id;
    let mut plugin = Approvals::new(context.clone());
    let asked = ask(&mut plugin, directory, "approve", &id, "").confirm.unwrap();
    assert!(asked.action == "confirm-approve" && asked.item == id && asked.text.contains("#7"));
    assert_eq!(approval::get(&context, &id).unwrap().state, State::Pending);
}

fn init(directory: &Path) -> bool {
    Command::new("git").args(["init", "-q"]).current_dir(directory).status().unwrap().success()
}
