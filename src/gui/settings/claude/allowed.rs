//! 「可以直接做的事」頁：列出、新增與刪除「以後都允許」的規則。

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use crate::actions::conversation::allowed;
use crate::gui::Gui;
use crate::gui::main::view::{list, short};
use crate::gui::ui::{Allowed, AppWindow, RuleGroup};
use am_core::locale::tr;
use am_core::problem::Outcome;

pub use crate::model::settings::ALLOWED as PAGE;

pub fn fill(gui: &Gui, window: &AppWindow) {
    let context = gui.context.borrow();
    let page = window.global::<Allowed<'_>>();
    let (folders, problem) = match allowed::all(&context) {
        Ok(found) => (found.folders, SharedString::new()),
        Err(problem) => (BTreeMap::new(), problem.to_string().into()),
    };
    let groups = folders.into_iter().map(|(folder, rules)| RuleGroup {
        folder: folder.display().to_string().into(),
        label: short(&context, &folder),
        rules: list(rules.into_iter().map(Into::into).collect()),
    });
    page.set_groups(list(groups.collect()));
    page.set_problem(problem);
}

/// 加進 `folder`；沒加成時留著打的字，說明原因
fn add(gui: &Gui, window: &AppWindow, folder: &Path, rule: &str) {
    let outcome = allowed::add(&gui.context.borrow(), folder, rule);
    fill(gui, window);
    let page = window.global::<Allowed<'_>>();
    match outcome {
        Ok(()) => page.set_typed(SharedString::new()),
        Err(problem) => page.set_problem(problem.to_string().into()),
    }
}

fn remove(gui: &Gui, window: &AppWindow, folder: &str, rule: &str) {
    let outcome: Outcome = allowed::remove(&gui.context.borrow(), Path::new(folder), rule);
    fill(gui, window);
    if let Err(problem) = outcome {
        window.global::<Allowed<'_>>().set_problem(problem.to_string().into());
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Allowed<'_>>();
    on!(gui, page, on_add, |target, shown, rule| {
        let mut dialog = rfd::FileDialog::new().set_title(tr("Add to a folder…"));
        // 從正在看的資料夾開始找
        if let Some(folder) = target.inspector.borrow().directory() {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            add(&target, &shown, &folder, &rule);
        }
    });
    on!(gui, page, on_remove, |target, shown, folder, rule| remove(&target, &shown, &folder, &rule));
}
