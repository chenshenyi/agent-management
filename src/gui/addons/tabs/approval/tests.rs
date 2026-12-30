use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use am_plugin::{Method, Plugin as _, Query, Response};
use tempfile::TempDir;

use super::Approvals;
use crate::actions::{Context, approval, plugins, session};
use crate::model::approval::part::{Checked, Part};
use crate::model::approval::reply::Link;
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
    assert_eq!(buttons, ["Passed", "Send back"]);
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
        (row.images.len(), ids(&row.buttons), ids(&row.aside))
    };
    let decide = vec!["approve".to_owned(), "reject".to_owned()];
    assert_eq!(shown(&context), (1, decide.clone(), vec!["device".to_owned()]));
    // 那個平台移除了就沒有按鈕，圖還在
    context.config.plugins.disabled.push("ios-simulator".to_owned());
    assert_eq!(shown(&context), (1, decide, Vec::new()));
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

#[test]
fn a_real_device_test_is_queued_from_the_tab_for_the_folder_it_was_opened_in() {
    let (_root, context, directories) = setup(&["work", "other"]);
    let (work, other) = (&directories[0], &directories[1]);
    let mut plugin = Approvals::new(context.clone());
    assert_eq!(ask(&mut plugin, work, "", "", "").footer[0].id, "queue");
    assert_eq!(ask(&mut plugin, work, "queue", "", "").fields.len(), 3);
    for (field, typed) in [("title", "登入"), ("body", "輸入密碼後要進首頁"), ("how", "TestFlight 12")] {
        ask(&mut plugin, work, &format!("set:{field}"), "", typed);
    }
    // 中途換看別的資料夾，仍排在打開表單的那個
    let added = ask(&mut plugin, other, "submit-form", "", "");
    assert_eq!(added.rows, []);
    let item = approval::list(&context, Some(work)).unwrap().remove(0);
    assert_eq!((item.kind.as_str(), item.content.target.as_str()), ("acceptance:real-device", "TestFlight 12"));
    let row = ask(&mut plugin, work, "", "", "").rows.remove(0);
    let buttons: Vec<(&str, &str)> = row.buttons.iter().map(|one| (one.id.as_str(), one.title.as_str())).collect();
    assert_eq!(buttons, [("approve", "Passed"), ("reject", "Send back")]);
    assert!(row.aside.is_empty(), "不能有打開模擬器的按鈕");
    assert!(row.meta.contains("TestFlight 12"), "{}", row.meta);
    assert!(ask(&mut plugin, work, "edit", &item.id, "").lines[0].contains("until you decide"));
    ask(&mut plugin, work, "cancel", "", "");

    let comment = format!("set:comment:{}", item.id);
    assert_eq!(ask(&mut plugin, work, &comment, "", "按了沒反應").rows[0].field.as_ref().unwrap().value, "按了沒反應");
    assert!(ask(&mut plugin, work, "reject", &item.id, "").message.contains("only kept here"));
    assert_eq!(approval::get(&context, &item.id).unwrap().note, "按了沒反應");
    // 移除了驗收就不能排
    let mut without = context;
    without.config.plugins.disabled.push("acceptance".to_owned());
    let shown = ask(&mut Approvals::new(without), work, "", "", "");
    assert!(shown.footer.iter().all(|one| one.id != "queue"));
}

#[test]
fn a_question_is_answered_on_its_card() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let wording = Content {
        title: "放哪裡？".to_owned(),
        options: ["Redis", "記憶體"].map(str::to_owned).to_vec(),
        recommend: Some(1),
        links: vec![Link::parse("MR 1=https://a.b/1")],
        ..Content::default()
    };
    let id = approval::add(&context, directory, "question", wording, None).unwrap().id;
    let mut plugin = Approvals::new(context.clone());
    let marks =
        |shown: &Response| shown.rows[0].choices.iter().map(|one| (one.title.clone(), one.checked)).collect::<Vec<_>>();
    let shown = ask(&mut plugin, directory, "", "", "");
    let (row, start) = (&shown.rows[0], "Start a new session to continue".to_owned());
    assert_eq!((row.label.as_str(), row.aside[0].title.as_str()), ("Question", "MR 1"));
    assert_eq!(marks(&shown), [("Redis (recommended)".into(), false), ("記憶體".into(), false), (start, false)]);
    assert!(ask(&mut plugin, directory, "answer", &id, "").message.contains("Choose an option"));
    ask(&mut plugin, directory, "pick:1", &id, "");
    // 只能選一個：換成後來選的
    let chosen = ask(&mut plugin, directory, "pick:2", &id, "");
    assert_eq!(marks(&chosen).iter().map(|one| one.1).collect::<Vec<_>>(), [false, true, false]);
    ask(&mut plugin, directory, &format!("set:comment:{id}"), "", "先這樣");
    // 收起來只剩標題，打開後回答還在
    let folded = ask(&mut plugin, directory, "fold", &id, "");
    assert!(folded.rows[0].choices.is_empty() && folded.rows[0].buttons.is_empty() && folded.rows[0].card);
    ask(&mut plugin, directory, "fold", &id, "");
    ask(&mut plugin, directory, "answer", &id, "");
    while ask(&mut plugin, directory, "", "", "").pending {
        thread::sleep(Duration::from_millis(5));
    }
    let reply = approval::get(&context, &id).unwrap().reply.unwrap();
    assert_eq!((reply.picks, reply.comment.as_str()), (vec![2], "先這樣"));
    let handled = ask(&mut plugin, directory, "state:handled", "", "");
    assert!(handled.rows[0].status.ends_with("✓ 記憶體\n先這樣"), "{}", handled.rows[0].status);
}

/// 等背景的送出做完
fn sent(plugin: &mut Approvals, directory: &Path) {
    while ask(plugin, directory, "", "", "").pending {
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn each_part_of_a_test_is_marked_on_its_own_card() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let part = |title: &str| Part { title: title.to_owned(), body: "怎麼試".to_owned(), ..Part::default() };
    let parts = vec![part("預設"), part("關閉")];
    let wording = Content { title: "登入".to_owned(), body: "x".to_owned(), parts, ..Content::default() };
    let id = approval::add(&context, directory, "acceptance:web", wording, None).unwrap().id;
    let mut plugin = Approvals::new(context.clone());
    let shown = ask(&mut plugin, directory, "", "", "");
    let rows: Vec<_> = shown.rows.iter().map(|one| (one.depth, one.text.as_str(), one.choices.len())).collect();
    // 整張卡片只剩「新開 session」
    assert_eq!(rows, [(0, "登入", 1), (1, "預設", 3), (1, "關閉", 3)]);
    assert!(shown.rows[0].buttons[0].disabled && shown.rows[0].meta.contains("0 of 2"));
    let (first, second) = (format!("{id}#1"), format!("{id}#2"));
    ask(&mut plugin, directory, &format!("set:comment:{second}"), "", "閃退");
    ask(&mut plugin, directory, "result:pass", &first, "");
    // 命令列標的在畫面上也看得到，打到一半的留言還在
    let marked = ask(&mut plugin, directory, "result:fail", &second, "");
    assert!(!marked.rows[0].buttons[0].disabled && marked.rows[2].choices[1].checked);
    assert_eq!(marked.rows[2].field.as_ref().unwrap().value, "閃退");
    let saved = approval::get(&context, &id).unwrap().reply.unwrap();
    assert_eq!((saved.part(1).verdict, saved.part(2).comment.as_str()), (Some(Checked::Pass), "閃退"));
    // 小卡片各自收合，收起來看得到結果；整張收起來就都不列
    let folded = ask(&mut plugin, directory, "fold", &second, "");
    assert_eq!((folded.rows[2].status.as_str(), folded.rows[2].choices.len()), ("Did not pass · 閃退", 0));
    assert_eq!(ask(&mut plugin, directory, "fold", &id, "").rows.len(), 1);
    ask(&mut plugin, directory, "fold", &id, "");
    ask(&mut plugin, directory, "approve", &id, "");
    sent(&mut plugin, directory);
    assert_eq!(approval::get(&context, &id).unwrap().state, State::Rejected);
    assert_eq!(ask(&mut plugin, directory, "state:handled", "", "").rows.len(), 3);
}

#[test]
fn a_card_can_wait_and_come_back_or_be_confirmed_another_way() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let id = propose(&context, directory, "acceptance:web", "看", "x");
    let mut plugin = Approvals::new(context.clone());
    let titles = |shown: &Response| shown.filters.iter().take(3).map(|one| one.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&ask(&mut plugin, directory, "", "", "")), ["Pending 1", "Handled", "Acceptance 1"]);
    ask(&mut plugin, directory, &format!("set:comment:{id}"), "", "等後端");
    let held = ask(&mut plugin, directory, "pause", &id, "");
    assert_eq!((held.message.as_str(), held.rows.len()), ("On hold", 0));
    let shown = ask(&mut plugin, directory, "state:paused", "", "");
    assert_eq!(titles(&shown), ["Pending", "On hold 1", "Handled"]);
    assert!(shown.rows[0].status.contains("等後端") && shown.rows[0].field.as_ref().unwrap().value.is_empty());
    ask(&mut plugin, directory, "resume", &id, "");
    assert!(approval::get(&context, &id).unwrap().waiting());
    ask(&mut plugin, directory, "via:test", &id, "");
    sent(&mut plugin, directory);
    assert_eq!(approval::get(&context, &id).unwrap().state, State::Done);
}

#[test]
fn a_checklist_is_confirmed_as_a_whole_or_explained() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let options = ["a", "b"].map(str::to_owned).to_vec();
    let details = [(2, "怎麼看 b".to_owned())].into();
    let wording = Content { title: "上線前".to_owned(), options, details, ..Content::default() };
    let add = || approval::add(&context, directory, "checklist", wording.clone(), None).unwrap().id;
    let (first, second) = (add(), add());
    let mut plugin = Approvals::new(context.clone());
    let shown = ask(&mut plugin, directory, "wrong", &first, "");
    assert!(shown.message.contains("Say what is wrong") && shown.rows[0].choices[1].section == "怎麼看 b");
    ask(&mut plugin, directory, "confirm-all", &second, "");
    ask(&mut plugin, directory, "pick:2", &first, "");
    ask(&mut plugin, directory, &format!("set:comment:{first}"), "", "a 沒過");
    ask(&mut plugin, directory, "wrong", &first, "");
    sent(&mut plugin, directory);
    let picks = |id: &str| approval::get(&context, id).unwrap().reply.unwrap().picks;
    assert_eq!((picks(&first), picks(&second)), (vec![2], vec![1, 2]));
}

#[test]
fn cards_are_grouped_under_the_session_that_proposed_them() {
    let (root, context, directories) = setup(&["work/a", "work/b"]);
    let work = root.path().join("work");
    let session = session::create(&context, &directories[0], "修登入", "").unwrap();
    let wording = |title: &str| Content { title: title.to_owned(), body: "x".to_owned(), ..Content::default() };
    for title in ["甲", "乙"] {
        approval::add(&context, &directories[0], "proposal:plan", wording(title), Some(&session.id)).unwrap();
    }
    propose(&context, &directories[1], "proposal:plan", "丙", "x");
    let mut plugin = Approvals::new(context);
    let shape = |shown: &Response| shown.rows.iter().map(|one| (one.depth, one.text.clone())).collect::<Vec<_>>();
    let tree = |rows: &[(u32, &str)]| rows.iter().map(|(depth, text)| (*depth, (*text).to_owned())).collect::<Vec<_>>();
    let shown = ask(&mut plugin, &work, "", "", "");
    assert_eq!(shape(&shown), tree(&[(0, "a"), (1, "修登入"), (2, "乙"), (2, "甲"), (0, "b"), (1, "丙")]));
    let folded = ask(&mut plugin, &work, "", &shown.rows[1].id, "");
    assert_eq!(shape(&folded), tree(&[(0, "a"), (1, "修登入"), (0, "b"), (1, "丙")]));
    assert_eq!(folded.rows[1].detail, "2");
}

#[test]
fn the_command_is_written_out_and_offered_only_while_the_queue_is_there() {
    let (_root, context, directories) = setup(&["work"]);
    let directory = &directories[0];
    let wording = Content {
        title: "Try".to_owned(),
        body: "x".to_owned(),
        run: "make try".to_owned(),
        tags: vec!["ios".to_owned()],
        ..Content::default()
    };
    approval::add(&context, directory, "acceptance:web", wording, None).unwrap();
    let mut plugin = Approvals::new(context.clone());
    let row = ask(&mut plugin, directory, "", "", "").rows.remove(0);
    assert!(row.meta.starts_with("#ios\n") && row.meta.ends_with("“Run” runs: make try"), "{}", row.meta);
    assert!(row.aside.iter().any(|one| one.id == "run" && !one.disabled));
    // 移除佇列之後不畫按鈕
    plugins::set_enabled(&context, &["heavy".to_owned()], false).unwrap();
    let mut reread = context;
    reread.refresh();
    assert_eq!(ask(&mut Approvals::new(reread), directory, "", "", "").rows[0].aside, []);
}
