//! 待辦分頁：目前資料夾的待辦清單。

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use crate::actions::{Context, todo};
use crate::gui::Gui;
use crate::gui::inspector::{Load, load, with_window};
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Inspector, TodoRow};
use crate::model::todo::Item;
use crate::system::problem::Outcome;

fn row(item: &Item) -> TodoRow {
    TodoRow { id: item.id.as_str().into(), text: item.text.as_str().into(), done: item.done }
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
    load(
        gui,
        Load::Todo,
        move || {
            change(&context, &target.directory)?;
            todo::list(&context, &target.directory)
        },
        |done, outcome: Outcome<Vec<Item>>| {
            with_window(done, |_, inspector| match outcome {
                Ok(items) => {
                    inspector.set_todos(list(items.iter().map(row).collect()));
                    inspector.set_todo_message(SharedString::new());
                }
                Err(problem) => inspector.set_todo_message(problem.to_string().into()),
            });
        },
    );
}

/// 重讀目前資料夾的待辦
pub fn reload(gui: &Gui) {
    run(gui, |_, _| Ok(()));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let adding = Rc::clone(gui);
    inspector.on_add_todo(move |text| {
        let text = text.to_string();
        run(&adding, move |context, directory| todo::add(context, directory, &text).map(drop));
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
