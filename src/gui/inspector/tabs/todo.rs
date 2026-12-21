//! 待辦分頁：目前資料夾的待辦清單。

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use crate::actions::{Context, todo};
use crate::gui::Gui;
use crate::gui::inspector::{Load, load, with_window};
use crate::gui::main::view::{list, sync};
use crate::gui::ui::{AppWindow, FilterOption, Inspector, TodoRow};
use am_core::problem::{Outcome, Problem};
use am_todo::{Item, Kind, outline};

fn rows(items: &[Item]) -> Vec<TodoRow> {
    outline(items)
        .into_iter()
        .map(|(depth, item)| TodoRow {
            id: item.id.as_str().into(),
            text: item.text.as_str().into(),
            done: item.done,
            kind: item.kind.name().into(),
            depth: i32::try_from(depth).unwrap_or_default(),
        })
        .collect()
}

pub fn clear(gui: &Gui) {
    with_window(gui, |_, inspector| {
        inspector.set_todos(list(Vec::new()));
        inspector.set_todo_message(SharedString::new());
    });
}

/// 在背景做 `change`，再讀出最新的清單放上畫面（讀取失敗或 `change` 失敗都顯示原因）
fn run(gui: &Gui, change: impl FnOnce(&Context, &Path) -> Outcome + Send + 'static) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    let context = gui.context.borrow().clone();
    let keys: Vec<String> = gui.todo_filter.borrow().iter().cloned().collect();
    load(
        gui,
        Load::Todo,
        move || {
            change(&context, &target.directory)?;
            todo::list_filtered(&context, &target.directory, keys.iter().map(String::as_str))
        },
        |done, outcome: Outcome<Vec<Item>>| {
            with_window(done, |_, inspector| match outcome {
                Ok(items) => {
                    sync(&inspector.get_todos(), rows(&items), PartialEq::eq, |new| inspector.set_todos(new));
                    inspector.set_todo_message(SharedString::new());
                }
                Err(problem) => inspector.set_todo_message(problem.to_string().into()),
            });
        },
    );
}

/// 篩選選單：狀態與類型兩組
fn fill_filter(gui: &Gui) {
    let chosen = gui.todo_filter.borrow().clone();
    let option = |key: String, label: &str, heading: &str| FilterOption {
        on: chosen.contains(&key),
        key: key.into(),
        label: label.into(),
        heading: heading.into(),
    };
    let mut options = vec![option("open".into(), "未完成", "狀態"), option("done".into(), "已完成", "")];
    for (index, kind) in Kind::ALL.into_iter().enumerate() {
        options.push(option(format!("kind:{}", kind.name()), kind.label(), if index == 0 { "類型" } else { "" }));
    }
    with_window(gui, |_, inspector| {
        let count = i32::try_from(chosen.len()).unwrap_or(i32::MAX);
        sync(&inspector.get_todo_filter(), options, PartialEq::eq, |new| inspector.set_todo_filter(new));
        inspector.set_todo_filter_count(count);
    });
}

/// 重讀目前資料夾的待辦
pub fn reload(gui: &Gui) {
    run(gui, |_, _| Ok(()));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let choosing = Rc::clone(gui);
    inspector.on_todo_filter_toggled(move |key, on| {
        {
            let mut keys = choosing.todo_filter.borrow_mut();
            if on {
                keys.insert(key.to_string());
            } else {
                keys.remove(key.as_str());
            }
        }
        fill_filter(&choosing);
        reload(&choosing);
    });
    let unfiltering = Rc::clone(gui);
    inspector.on_todo_filter_cleared(move || {
        unfiltering.todo_filter.borrow_mut().clear();
        fill_filter(&unfiltering);
        reload(&unfiltering);
    });
    fill_filter(gui);
    let adding = Rc::clone(gui);
    inspector.on_add_todo(move |text, parent| {
        let (text, parent) = (text.to_string(), parent.to_string());
        run(&adding, move |context, directory| {
            let parent = Some(parent.as_str()).filter(|id| !id.is_empty());
            todo::add(context, directory, &text, Kind::Todo, parent).map(drop)
        });
    });
    let marking = Rc::clone(gui);
    inspector.on_set_todo_kind(move |id, kind| {
        let (id, kind) = (id.to_string(), kind.to_string());
        run(&marking, move |context, directory| {
            todo::set_kind(context, directory, &id, Kind::parse(&kind).map_err(Problem::Refused)?)
        });
    });
    let toggling = Rc::clone(gui);
    inspector.on_toggle_todo(move |id, done| {
        let id = id.to_string();
        run(&toggling, move |context, directory| todo::set_done(context, directory, &id, done));
    });
    let removing = Rc::clone(gui);
    inspector.on_remove_todo(move |id| {
        let id = id.to_string();
        run(&removing, move |context, directory| todo::remove(context, directory, &id));
    });
    let clearing = Rc::clone(gui);
    inspector.on_clear_done_todos(move || {
        run(&clearing, |context, directory| todo::clear_done(context, directory).map(drop));
    });
}
