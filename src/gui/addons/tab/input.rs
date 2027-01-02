//! 使用者在分頁裡按的、打的與拖的：變成給那一個功能的請求。

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle as _, Model as _};

use super::super::super::refer;
use super::super::super::ui::{AppWindow, Inspector};
use super::{Gui, Kind, bar, menu, order, panes, rearrange, refresh, select, send, stack};
use crate::model::panel::{TabRow, TabSpot};

/// 打字停多久才問
const TYPING: Duration = Duration::from_millis(250);

/// 一個功能的欄位裡打了還沒送的字現在就送
fn flush(gui: &Gui, name: &str) {
    let live = gui.addons.tab.lives.of(name);
    if let Some(action) = live.typed.take() {
        live.typing.stop();
        refresh(gui, name, None, Some(action));
    }
}

/// 打了一個字：停一下才送；換了欄位或按了 Enter 時，前一個欄位的先送
fn field(gui: &Rc<Gui>, name: &str, id: &str, text: &str, submit: bool) {
    let live = gui.addons.tab.lives.of(name);
    let action = format!("set:{id}");
    if submit || live.typed.borrow().as_ref().is_some_and(|other| *other != action) {
        flush(gui, name);
    }
    live.input.replace(text.to_owned());
    if submit {
        refresh(gui, name, None, Some(format!("submit:{id}")));
    } else {
        let (later, of) = (Rc::clone(gui), name.to_owned());
        live.typed.replace(Some(action));
        live.typing.start(slint::TimerMode::SingleShot, TYPING, move || flush(&later, &of));
    }
}

/// 拖一列放開：`index` 是落在這個功能的第幾列，超出清單就是根目錄
fn dropped(gui: &Gui, page: &Inspector<'_>, name: &str, from: String, index: i32) {
    let row = usize::try_from(index).ok().and_then(|at| panes::get(page, name)?.rows.row_data(at));
    let target = row.map_or_else(String::new, |one| one.id.to_string());
    gui.addons.tab.lives.of(name).drop_target.replace(Some(target));
    refresh(gui, name, Some(from), Some("move".to_owned()));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Inspector<'_>>();
    on!(gui, page, on_external_pick, |target, _shown, name, id| refresh(&target, &name, Some(id.to_string()), None));
    on!(gui, page, on_external_split_done, |target, _shown, name, percent| refresh(
        &target,
        &name,
        None,
        Some(format!("split:{percent}"))
    ));
    on!(gui, page, on_external_drop, |target, shown, name, from, index| dropped(
        &target,
        &shown.global::<Inspector<'_>>(),
        &name,
        from.to_string(),
        index
    ));
    on!(gui, page, on_external_act, |target, _shown, name, row, action| {
        if refer::row_action(&target, &action) {
            return;
        }
        flush(&target, &name);
        let row = Some(row.to_string()).filter(|id| !id.is_empty());
        refresh(&target, &name, row, Some(action.to_string()));
    });
    on!(gui, page, on_external_submit, |target, _shown, name, text| {
        let live = target.addons.tab.lives.of(&name);
        live.typing.stop();
        live.input.replace(text.to_string());
        refresh(&target, &name, None, Some("submit".to_owned()));
        live.input.borrow_mut().clear();
    });
    on!(gui, page, on_external_field, |target, _shown, name, id, text, submit| field(
        &target, &name, &id, &text, submit
    ));
    on!(gui, page, on_external_typed, |target, _shown, name, text| {
        let live = target.addons.tab.lives.of(&name);
        live.input.replace(text.to_string());
        let (later, of) = (Rc::clone(&target), name.to_string());
        live.typing.start(slint::TimerMode::SingleShot, TYPING, move || send(&later, &of, Kind::Typed, None, None));
    });
    on!(gui, page, on_external_select, |target, _shown, name| select(&target, &name));
    on!(gui, page, on_tab_front, |target, _shown, name, front| bar::set_front(&target, &name, front));
    on!(gui, page, on_tab_placed, |target, _shown, name, other, after| {
        let other = other.into();
        let spot = if after { TabSpot::After(other) } else { TabSpot::Before(other) };
        rearrange(&target, TabRow::Move { name: name.into(), spot });
    });
    let moving = Rc::clone(gui);
    order::bind_moving(window, move |change| rearrange(&moving, change));
    menu::bind(window, gui);
    stack::bind(window, gui);
}
