//! 除錯用的「點選標記」：開著時點畫面上任何位置就標記那裡、查出那裡有哪些元件，
//! 輸入想做的調整後，連同位置與元件整理成一段文字，直接送給開發本程式的 session（`actions/session/report.rs`）；
//! 送不出去就放進剪貼簿。
//! 開關：Cmd+Option+D、命令列 `ui pick`；Esc 離開。元件靠除錯資訊找到（`build.rs`）。

use std::cell::Cell;
use std::rc::{Rc, Weak};

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use slint::ComponentHandle as _;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use crate::actions::Context;
use crate::actions::session::{self, Launch};
use crate::gui::ui::{AppWindow, Pick};
use crate::gui::{Gui, inspector};
use am_core::locale::tr;
use am_core::trf;

/// 最多列出幾層元件（由內往外數）
const DEPTH: usize = 8;

thread_local! {
    /// 目前按著的修飾鍵（winit 的鍵盤事件不帶，要自己記）
    static MODIFIERS: Cell<ModifiersState> = const { Cell::new(ModifiersState::empty()) };
}

/// 現在按著的修飾鍵
pub fn held() -> ModifiersState {
    MODIFIERS.with(Cell::get)
}

/// 開或關點選模式；關掉時清掉標記
pub fn set(gui: &Gui, on: bool) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let pick = window.global::<Pick<'_>>();
    pick.set_marked(false);
    pick.set_result("".into());
    pick.set_active(on);
}

fn toggle(gui: &Gui) {
    let on = gui.window.upgrade().is_some_and(|window| window.global::<Pick<'_>>().get_active());
    set(gui, !on);
}

/// 點選模式現在開著
fn active(gui: &Gui) -> bool {
    gui.window.upgrade().is_some_and(|window| window.global::<Pick<'_>>().get_active())
}

/// 快捷鍵與 Esc；用實體按鍵比對，不受輸入法影響
pub fn handle(gui: &Weak<Gui>, event: &WindowEvent) {
    if let WindowEvent::ModifiersChanged(modifiers) = event {
        MODIFIERS.with(|held| held.set(modifiers.state()));
    }
    let WindowEvent::KeyboardInput { event, .. } = event else {
        return;
    };
    if event.state != ElementState::Pressed || event.repeat {
        return;
    }
    let held = held();
    let Some(gui) = gui.upgrade() else {
        return;
    };
    if event.physical_key == PhysicalKey::Code(KeyCode::KeyD) && held.super_key() && held.alt_key() {
        toggle(&gui);
    } else if event.physical_key == PhysicalKey::Code(KeyCode::Escape) && active(&gui) {
        set(&gui, false);
    }
}

/// 一個元件的一行描述：型別、id、輔助功能標籤、位置與大小
fn describe(element: &ElementHandle) -> Option<String> {
    let kind = element.type_name()?;
    let id =
        element.id().filter(|id| !id.is_empty() && **id != *kind).map_or_else(String::new, |id| format!(" [{id}]"));
    let label = element
        .accessible_label()
        .filter(|label| !label.is_empty())
        .map_or_else(String::new, |label| trf!(" “{label}”", label));
    let (at, size) = (element.absolute_position(), element.size());
    Some(format!("{kind}{id}{label} @({:.0}, {:.0}) {:.0}×{:.0}", at.x, at.y, size.width, size.height))
}

/// 點的位置有哪些元件，由外往內。查的時候先把浮層藏起來（走訪會跳過看不見的元件），才不會只列出它自己
fn elements_at(window: &AppWindow, x: f32, y: f32) -> Vec<String> {
    let pick = window.global::<Pick<'_>>();
    let active = pick.get_active();
    pick.set_active(false);
    let found = ElementQuery::from_root(window)
        .match_predicate(move |element| {
            let (at, size) = (element.absolute_position(), element.size());
            x >= at.x && x < at.x + size.width && y >= at.y && y < at.y + size.height
        })
        .find_all();
    let mut lines: Vec<String> = found.iter().filter_map(describe).collect();
    pick.set_active(active);
    lines.dedup();
    let skip = lines.len().saturating_sub(DEPTH);
    lines.split_off(skip)
}

fn window_size(window: &AppWindow) -> (f32, f32) {
    let logical = window.window().size().to_logical(window.window().scale_factor());
    (logical.width, logical.height)
}

/// 要交給 agent 的那段文字
fn report(window: &AppWindow, selected: &str, note: &str) -> String {
    let pick = window.global::<Pick<'_>>();
    let (x, y) = (pick.get_mark_x(), pick.get_mark_y());
    let (width, height) = window_size(window);
    let elements = elements_at(window, x, y).iter().map(|line| format!("- {line}")).collect::<Vec<_>>().join("\n");
    trf!(
        "UI adjustment (Agent Management window {width}×{height}, coordinates in logical pixels)\nMarked position: ({x}, {y}), page {page}, selected `{selected}`\nElements there (outer → inner):\n{elements}\nWanted change: {note}",
        width = format!("{width:.0}"),
        height = format!("{height:.0}"),
        x = format!("{x:.0}"),
        y = format!("{y:.0}"),
        page = window.get_page(),
        selected,
        elements,
        note = note.trim()
    )
}

fn say_result(gui: &Gui, text: &str) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Pick<'_>>().set_result(text.into());
    }
}

/// 在背景送出；失敗把文字留在剪貼簿，打的字才不會白費
fn deliver(gui: &Gui, text: String) {
    let kept = text.clone();
    let work = move |context: &Context| session::report::send(context, &text);
    gui.spawn(tr("Sending…"), work, move |done, outcome| match outcome {
        Ok((found, launch)) => {
            let how = match launch {
                Launch::Queued => tr("The agent is still running; queued for"),
                Launch::Untrusted => tr("The folder is not trusted yet; opened in a terminal:"),
                Launch::Background | Launch::Terminal => tr("Sent to"),
            };
            say_result(done, &trf!("{how} “{title}”", how, title = found.title));
        }
        Err(problem) => {
            inspector::copy_text(done, &kept);
            say_result(done, &trf!("Could not send it: {problem} (the text was copied to the clipboard)", problem));
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let pick = window.global::<Pick<'_>>();
    let weak = window.as_weak();
    pick.on_picked(move |x, y| {
        let Some(shown) = weak.upgrade() else {
            return;
        };
        let lines = elements_at(&shown, x, y);
        let (width, height) = window_size(&shown);
        let innermost = lines.iter().rev().take(3).rev().map(String::as_str).collect::<Vec<_>>().join("\n");
        shown.global::<Pick<'_>>().set_target(format!("({x:.0}, {y:.0}) / {width:.0}×{height:.0}\n{innermost}").into());
    });
    let submitting = Rc::clone(gui);
    pick.on_submit(move |note| {
        let Some(shown) = submitting.window.upgrade() else {
            return;
        };
        if note.trim().is_empty() {
            shown.global::<Pick<'_>>().set_result(tr("Enter the change you want first").into());
            return;
        }
        let selected = submitting.selected.borrow().clone();
        deliver(&submitting, report(&shown, &selected, &note));
    });
    let cancelling = Rc::clone(gui);
    pick.on_cancel(move || set(&cancelling, false));
}

#[cfg(test)]
mod tests {
    use i_slint_backend_testing::init_no_event_loop;

    use super::*;

    #[test]
    fn a_point_inside_the_window_lists_its_elements_outermost_first() {
        init_no_event_loop();
        let window = AppWindow::new().unwrap();
        window.show().unwrap();
        // 開著浮層時查的是它底下的元件
        window.global::<Pick<'_>>().set_active(true);
        let lines = elements_at(&window, 300.0, 100.0);
        assert!(!lines.is_empty(), "no element found: the debug info may be missing");
        assert!(lines.len() <= DEPTH);
        assert!(lines.iter().all(|line| line.contains('@')), "{lines:?}");
        assert!(lines.iter().any(|line| line.contains("AppWindow::middle")), "{lines:?}");
        assert!(window.global::<Pick<'_>>().get_active());
        assert_eq!(elements_at(&window, -50.0, -50.0).len(), 0);
    }

    #[test]
    fn the_report_carries_the_mark_and_the_note() {
        init_no_event_loop();
        let window = AppWindow::new().unwrap();
        window.show().unwrap();
        let pick = window.global::<Pick<'_>>();
        pick.set_mark_x(300.0);
        pick.set_mark_y(100.0);
        let text = report(&window, "session:a", " 把這裡加高 ");
        assert!(text.contains("Marked position: (300, 100)"), "{text}");
        assert!(text.contains("Wanted change: 把這裡加高"), "{text}");
    }
}
