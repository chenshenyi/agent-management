//! 側欄的篩選：選單上有哪些、選了哪些；選了就重算側欄。

use std::collections::BTreeSet;
use std::rc::Rc;

use slint::ComponentHandle as _;

use super::view::sync;
use crate::actions::filter::{self, Choice};
use crate::gui::Gui;
use crate::gui::addons::filter as external;
use crate::gui::ui::{AppWindow, FilterOption, Filters};

/// 內建的加上外部 plugin 提供的
fn choices(gui: &Gui) -> Vec<Choice> {
    let mut all = filter::builtin(&gui.context.borrow());
    all.extend(external::choices(gui));
    all
}

/// 選單照目前有的項目與選了的重填；已經不存在的項目從選擇裡拿掉
pub fn fill(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let all = choices(gui);
    let keys: BTreeSet<String> = all.iter().map(|one| one.key.clone()).collect();
    gui.filters.borrow_mut().retain(|key| keys.contains(key));
    let selected = gui.filters.borrow().clone();
    let rows = all.iter().map(|one| FilterOption {
        key: one.key.as_str().into(),
        label: one.label.as_str().into(),
        on: selected.contains(&one.key),
    });
    let shown = window.global::<Filters<'_>>();
    sync(&shown.get_options(), rows.collect(), PartialEq::eq, |model| shown.set_options(model));
    shown.set_any(!selected.is_empty());
}

/// 命令列的 `ui filter`：換成指定的這幾個
pub fn set(gui: &Gui, keys: BTreeSet<String>) {
    gui.filters.replace(keys);
    fill(gui);
    gui.refresh();
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let toggling = Rc::clone(gui);
    window.global::<Filters<'_>>().on_toggled(move |key, on| {
        {
            let mut keys = toggling.filters.borrow_mut();
            if on {
                keys.insert(key.to_string());
            } else {
                keys.remove(key.as_str());
            }
        }
        fill(&toggling);
        toggling.refresh();
    });
}
