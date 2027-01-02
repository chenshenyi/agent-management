//! 視窗外框：紅黃綠按鈕放進自己的標題區（內容延伸到標題列底下），由標題區拖動、雙擊縮放視窗。

use i_slint_backend_winit::Backend;
use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindowButton};
use slint::platform::set_platform;
use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS as _;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use slint::winit_030::winit::window::Window;
use slint::{ComponentHandle as _, PlatformError, Timer};

use super::ui::{AppWindow, Chrome};

pub mod quit;
pub mod said;

use std::time::Duration;

/// 視窗建立後多久去讀按鈕位置
const MEASURE_AFTER: Duration = Duration::from_millis(150);

/// 紅黃綠按鈕的位置，單位是邏輯像素，從視窗左上角算
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lights {
    center_y: f64,
    right: f64,
}

#[expect(unsafe_code, reason = "把 winit 給的 NSView 指標轉成 AppKit 物件，指標在視窗存活期間有效")]
fn lights(window: &Window) -> Option<Lights> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: winit 保證這個指標是視窗裡有效的 NSView；retain 之後不會比它存活更久
    let view: Retained<NSView> = unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }?;
    let native = view.window()?;
    let height = native.frame().size.height;
    let rect = |button| {
        let found = native.standardWindowButton(button)?;
        Some(found.convertRect_toView(found.bounds(), None))
    };
    let close = rect(NSWindowButton::NSWindowCloseButton)?;
    let zoom = rect(NSWindowButton::NSWindowZoomButton)?;
    // AppKit 的 y 從下往上
    Some(Lights {
        center_y: height - (close.origin.y + close.size.height / 2.0),
        right: zoom.origin.x + zoom.size.width,
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "像素值遠小於 f32 的精度範圍，轉成畫面用的單精度浮點數"
)]
const fn pixels(value: f64) -> f32 {
    value as f32
}

/// 視窗出現後量紅黃綠按鈕，讓標題區的高度與按鈕對齊；量不到就用預設值
pub fn align(window: &AppWindow) {
    let weak = window.as_weak();
    Timer::single_shot(MEASURE_AFTER, move || {
        let Some(shown) = weak.upgrade() else {
            return;
        };
        let Some(Some(found)) = shown.window().with_winit_window(lights) else {
            return;
        };
        let chrome = shown.global::<Chrome<'_>>();
        chrome.set_center(pixels(found.center_y));
        chrome.set_inset(pixels(found.right));
    });
}

/// 建立視窗前呼叫：標題列透明、不寫標題，內容延伸到標題列底下。
/// 不用 Slint 的預設選單列，選單列自己裝（`gui/menus/bar`）；它每次啟用視窗都會裝回去，`BackendSelector` 沒有關掉的選項
pub fn select_backend() -> Result<(), PlatformError> {
    let backend = Backend::builder()
        .with_default_menu_bar(false)
        .with_window_attributes_hook(|attributes| {
            attributes.with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true)
        })
        .build()?;
    set_platform(Box::new(backend)).map_err(PlatformError::SetPlatformError)
}

pub fn bind(window: &AppWindow) {
    let dragging = window.as_weak();
    window.on_drag_window(move || {
        if let Some(shown) = dragging.upgrade() {
            // 拖動失敗（例如滑鼠已經放開）不用處理
            shown.window().with_winit_window(|native| drop(native.drag_window()));
        }
    });
    let zooming = window.as_weak();
    window.on_zoom_window(move || {
        if let Some(shown) = zooming.upgrade() {
            shown.window().with_winit_window(|native| native.set_maximized(!native.is_maximized()));
        }
    });
}
