//! 照名稱找元件、送滑鼠事件。

use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition};

use crate::gui::ui::AppWindow;

/// 按鈕與它裡面的字都叫這個名稱，只算按鈕
pub fn labelled(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    let found = ElementHandle::find_by_accessible_label(window, label);
    found.filter(|one| one.accessible_role() != Some(AccessibleRole::Text)).collect()
}

/// 狀態列中間那一行現在寫什麼
pub fn status(window: &AppWindow) -> String {
    let line = ElementHandle::find_by_element_id(window, "SaidLine::line").next();
    line.and_then(|one| one.accessible_label()).map_or_default(Into::into)
}

/// 某一種元件裡叫這個名稱的
pub fn named(window: &AppWindow, kind: &str, label: &str) -> Vec<ElementHandle> {
    let all = ElementHandle::find_by_element_type_name(window, kind);
    all.filter(|one| one.accessible_label().as_deref() == Some(label)).collect()
}

/// 只有一個叫這個名稱的按鈕，按下去
pub fn press(window: &AppWindow, label: &str) {
    let [button] =
        labelled(window, label).try_into().unwrap_or_else(|found: Vec<_>| panic!("{label}: {}", found.len()));
    button.invoke_accessible_default_action();
}

pub fn center(one: &ElementHandle) -> LogicalPosition {
    let (at, size) = (one.absolute_position(), one.size());
    LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
}

/// 按住移過去
pub fn hold(window: &AppWindow, from: LogicalPosition, to: LogicalPosition) {
    for event in [
        WindowEvent::PointerMoved { position: from },
        WindowEvent::PointerPressed { position: from, button: PointerEventButton::Left },
        WindowEvent::PointerMoved { position: to },
    ] {
        window.window().dispatch_event(event);
    }
}

pub fn release(window: &AppWindow, position: LogicalPosition) {
    window.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
}

pub fn drag(window: &AppWindow, from: LogicalPosition, to: LogicalPosition) {
    hold(window, from, to);
    release(window, to);
}

pub fn click(window: &AppWindow, at: LogicalPosition) {
    drag(window, at, at);
}

/// 打開著的選單裡叫這個名稱的項目。彈出層從視窗左上角鋪起，量到的就是視窗座標
pub fn items(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    let rows = ElementHandle::find_by_element_type_name(window, "MenuRow");
    let touches = rows.flat_map(|row| row.query_descendants().match_inherits("TouchArea").find_all());
    touches.filter(|one| one.accessible_label().as_deref() == Some(label)).collect()
}

/// 打開「⋯」，按裡面的一項
pub fn choose(window: &AppWindow, more: &str, item: &str) {
    let [button] = labelled(window, more).try_into().unwrap_or_else(|found: Vec<_>| panic!("{more}: {}", found.len()));
    choose_from(window, &button, item);
}

pub fn choose_from(window: &AppWindow, button: &ElementHandle, item: &str) {
    button.invoke_accessible_default_action();
    pick(window, item);
}

pub fn right_click(window: &AppWindow, at: LogicalPosition) {
    let button = PointerEventButton::Right;
    window.window().dispatch_event(WindowEvent::PointerMoved { position: at });
    window.window().dispatch_event(WindowEvent::PointerPressed { position: at, button });
    window.window().dispatch_event(WindowEvent::PointerReleased { position: at, button });
    mock_elapsed_time(Duration::from_millis(50));
}

/// 在 `at` 按右鍵，按選單裡的一項
pub fn choose_at(window: &AppWindow, at: LogicalPosition, item: &str) {
    right_click(window, at);
    pick(window, item);
}

/// 用滑鼠按打開著的選單裡的一項
pub fn pick(window: &AppWindow, item: &str) {
    mock_elapsed_time(Duration::from_millis(50));
    let [choice] = items(window, item).try_into().unwrap_or_else(|found: Vec<_>| panic!("{item}: {}", found.len()));
    click(window, center(&choice));
    mock_elapsed_time(Duration::from_millis(50));
}
