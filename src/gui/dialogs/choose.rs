//! 從清單挑一個的對話框（例如把快速指令複製到哪個資料夾）；挑了送回分頁 plugin，worktree 的狀態在這裡直接做。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::main::marks;
use super::super::main::view::list;
use super::super::ui::{AppWindow, ChoiceRow, DialogKind, Dialogs};
use super::super::{Gui, addons};
use super::{close, open};
use am_plugin::Choose;

/// `name` 是要的那個分頁功能，挑了送回給它
pub fn ask(gui: &Gui, window: &AppWindow, name: &str, choose: Choose) {
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_choose_heading(choose.title.as_str().into());
    dialogs.set_choose_filter(SharedString::new());
    gui.dialog.borrow_mut().choose = Some((name.to_owned(), choose));
    fill(gui, window);
    open(window, DialogKind::Choose);
}

/// 名稱或小字含有篩選的字（不分大小寫）；有在篩選時不縮排，上一層不一定在清單上
fn fill(gui: &Gui, window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let wanted = dialogs.get_choose_filter().trim().to_lowercase();
    let state = gui.dialog.borrow();
    let all = state.choose.iter().flat_map(|(_, one)| &one.options);
    let matching = all.filter(|one| format!("{} {}", one.text, one.detail).to_lowercase().contains(&wanted));
    let rows = matching.map(|one| ChoiceRow {
        id: one.id.as_str().into(),
        text: one.text.as_str().into(),
        detail: one.detail.as_str().into(),
        depth: if wanted.is_empty() { i32::try_from(one.depth).unwrap_or_default() } else { 0 },
    });
    dialogs.set_choices(list(rows.collect()));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let dialogs = window.global::<Dialogs<'_>>();
    let filtering = Rc::clone(gui);
    dialogs.on_filter_choices(move || {
        if let Some(shown) = filtering.window.upgrade() {
            fill(&filtering, &shown);
        }
    });
    let choosing = Rc::clone(gui);
    dialogs.on_chosen(move |id| {
        let found = choosing.dialog.borrow_mut().choose.take();
        if let Some((shown, (name, choose))) = choosing.window.upgrade().zip(found) {
            close(&shown);
            if choose.action == marks::STATUS {
                return marks::chosen(&choosing, &choose.item, &id);
            }
            let item = Some(choose.item).filter(|one| !one.is_empty());
            addons::tab::act_with_input(&choosing, &name, item, choose.action, id.to_string());
        }
    });
}
