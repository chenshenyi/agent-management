//! 「可以直接做的事」頁：列出與刪除「以後都允許」的規則。

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use crate::actions::conversation::allowed;
use crate::gui::Gui;
use crate::gui::main::view::{list, short};
use crate::gui::ui::{Allowed, AppWindow, RuleGroup};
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

fn remove(gui: &Gui, window: &AppWindow, folder: &str, rule: &str) {
    let outcome: Outcome = allowed::remove(&gui.context.borrow(), Path::new(folder), rule);
    fill(gui, window);
    if let Err(problem) = outcome {
        window.global::<Allowed<'_>>().set_problem(problem.to_string().into());
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let target = Rc::clone(gui);
    window.global::<Allowed<'_>>().on_remove(move |folder, rule| {
        if let Some(shown) = target.window.upgrade() {
            remove(&target, &shown, &folder, &rule);
        }
    });
}
