//! 網頁元件（網頁與終端機）該在哪裡、現在能不能出現：它蓋在 Slint 的畫面上面，有東西要疊在那裡時就得讓開。

use i_slint_core::item_tree::ItemTreeRc;
use i_slint_core::window::{PopupWindowLocation, WindowInner, WindowKind};
use slint::ComponentHandle as _;

use crate::gui::ui::{AppWindow, DialogKind, Dialogs, Pick, Web};
use am_webview::Frame;

fn overlaps(one: Frame, other: Frame) -> bool {
    one.x < other.x + other.width
        && other.x < one.x + one.width
        && one.y < other.y + other.height
        && other.y < one.y + one.height
}

/// 有打開的下拉選單或彈窗蓋到 `frame`；滑過的提示不算，不然滑鼠經過網頁就一直閃
fn covered(window: &AppWindow, frame: Frame) -> bool {
    let inner = WindowInner::from_pub(window.window());
    inner.active_popups().iter().any(|popup| {
        let PopupWindowLocation::ChildWindow(at) = &popup.location else {
            return false;
        };
        let size = ItemTreeRc::borrow_pin(&popup.component).as_ref().item_geometry(0).size;
        let area = Frame { x: at.x, y: at.y, width: size.width, height: size.height };
        !matches!(popup.window_kind, WindowKind::ToolTip) && overlaps(area, frame)
    })
}

/// 沒有東西要疊在 `frame` 上面，也已經排好版
pub fn free(window: &AppWindow, frame: Frame) -> bool {
    window.global::<Dialogs<'_>>().get_kind() == DialogKind::None
        && !window.global::<Pick<'_>>().get_active()
        && frame.width > 0.0
        && !covered(window, frame)
}

/// 網頁現在要放的位置；要讓開時是 `None`
pub fn frame(window: &AppWindow) -> Option<Frame> {
    let page = window.global::<Web<'_>>();
    let frame = Frame { x: page.get_left(), y: page.get_top(), width: page.get_width(), height: page.get_height() };
    (page.get_opened() && free(window, frame)).then_some(frame)
}

#[cfg(test)]
mod tests {
    use am_webview::Frame;

    use super::overlaps;

    #[test]
    fn only_things_on_top_of_the_page_count() {
        let page = Frame { x: 300.0, y: 80.0, width: 600.0, height: 500.0 };
        let menu = |x: f32, y: f32| Frame { x, y, width: 280.0, height: 100.0 };
        assert!(overlaps(page, menu(800.0, 540.0)) && overlaps(menu(100.0, 100.0), page));
        // 只是貼著邊
        assert!(!overlaps(page, menu(20.0, 100.0)) && !overlaps(page, menu(400.0, 580.0)));
    }
}
