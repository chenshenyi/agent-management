//! 注音等輸入法直接送出的全形標點（沒有組字過程，例：Shift+，→「，」）。
//! winit 的 macOS 後端只在「有組字中的文字」時才收 `insertText:`，直接插入的字被丟掉，
//! 接著只轉送按鍵本身的字元（半形的 `<`、`,`），所以輸入框拿到的是錯的標點。
//! 這裡在 `insertText:replacementRange:` 旁邊記下輸入法實際給的字，緊接著的那個按鍵事件文字不一樣時，換成輸入法給的。

pub mod command;

use std::ffi::{CStr, c_char};
use std::mem;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;
use objc2_app_kit::NSView;
use slint::platform::WindowEvent as SlintEvent;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use slint::winit_030::{EventResult, WinitWindowAccessor as _};
use slint::{ComponentHandle, Timer};

/// `insertText:` 之後多久內的按鍵事件才算同一次按鍵
const SAME_KEY: Duration = Duration::from_millis(100);
/// 視窗建立後多久去掛（等 winit 的 view 建好）
const INSTALL_AFTER: Duration = Duration::from_millis(200);

/// `NSRange`（兩個 `NSUInteger`）
#[repr(C)]
#[derive(Clone, Copy)]
struct Range {
    location: usize,
    length: usize,
}

type InsertText = unsafe extern "C" fn(&AnyObject, Sel, &AnyObject, Range);

/// 原本的 `insertText:replacementRange:`
static ORIGINAL: OnceLock<InsertText> = OnceLock::new();
/// 最近一次沒有組字中的文字就直接插入的字
static DIRECT: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// 按鍵事件的文字跟輸入法直接給的不一樣時，回傳要改用的文字
fn replacement(direct: Option<(String, Instant)>, key_text: Option<&str>) -> Option<String> {
    let (text, at) = direct?;
    (at.elapsed() < SAME_KEY && !text.is_empty() && key_text != Some(text.as_str())).then_some(text)
}

#[expect(unsafe_code, reason = "呼叫 Objective-C 的 NSString／NSAttributedString，指標來自 AppKit 傳進來的參數")]
fn text_of(string: &AnyObject) -> Option<String> {
    // SAFETY: AppKit 傳進來的是 NSString 或 NSAttributedString；兩種都回應 UTF8String（後者先取 `string`）
    unsafe {
        let attributed: bool = msg_send![string, respondsToSelector: sel!(string)];
        let plain: *const AnyObject = if attributed { msg_send![string, string] } else { string };
        let chars: *const c_char = msg_send![plain, UTF8String];
        (!chars.is_null()).then(|| CStr::from_ptr(chars).to_string_lossy().into_owned())
    }
}

#[expect(
    unsafe_code,
    reason = "取代 Objective-C 方法的實作，簽章與 NSTextInputClient 的 insertText:replacementRange: 一致"
)]
extern "C" fn insert_text(this: &AnyObject, command: Sel, string: &AnyObject, range: Range) {
    // SAFETY: 呼叫 NSTextInputClient 的 hasMarkedText（沒有參數、回傳 BOOL）
    let marked: bool = unsafe { msg_send![this, hasMarkedText] };
    if !marked
        && let Some(text) = text_of(string)
        && !text.chars().next().is_some_and(char::is_control)
        && let Ok(mut direct) = DIRECT.lock()
    {
        *direct = Some((text, Instant::now()));
    }
    if let Some(original) = ORIGINAL.get() {
        // SAFETY: 原本的實作，參數照原樣交回去
        unsafe { original(this, command, string, range) };
    }
}

#[expect(unsafe_code, reason = "把 winit 給的 NSView 指標轉成 AppKit 物件，並換掉它的類別上的一個方法")]
fn install(window: &slint::Window) {
    let Some(Some(class)) = window.with_winit_window(|native| {
        let RawWindowHandle::AppKit(handle) = native.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: winit 保證這個指標是視窗裡有效的 NSView
        let view: Retained<NSView> = unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }?;
        Some(view.class())
    }) else {
        return;
    };
    swap(class);
}

#[expect(unsafe_code, reason = "換掉 winit 的 view 類別上 insertText:replacementRange: 的實作")]
fn swap(class: &AnyClass) {
    let Some(method) = class.instance_method(sel!(insertText:replacementRange:)) else {
        return;
    };
    if ORIGINAL.get().is_some() {
        return;
    }
    // SAFETY: 新舊實作的簽章都是 (id, SEL, id, NSRange) -> void，與這個方法的型別一致
    unsafe {
        let ours: Imp = mem::transmute::<InsertText, Imp>(insert_text);
        let original = method.set_implementation(ours);
        ORIGINAL.get_or_init(|| mem::transmute::<Imp, InsertText>(original));
    }
}

/// 視窗出現後把輸入法的補強掛上去
pub fn install_later<T: ComponentHandle + 'static>(window: &T) {
    let weak = window.as_weak();
    Timer::single_shot(INSTALL_AFTER, move || {
        if let Some(shown) = weak.upgrade() {
            install(shown.window());
        }
    });
}

/// 按鍵事件的文字跟輸入法直接給的不一樣時，換成輸入法給的（原本的按鍵事件不再往下送）
pub fn filter(slint_window: &slint::Window, event: &WindowEvent) -> EventResult {
    let WindowEvent::KeyboardInput { event: key, .. } = event else {
        return EventResult::Propagate;
    };
    if key.state != ElementState::Pressed {
        return EventResult::Propagate;
    }
    let direct = DIRECT.lock().ok().and_then(|mut direct| direct.take());
    let Some(text) = replacement(direct, key.text.as_deref()) else {
        return EventResult::Propagate;
    };
    let text = text.as_str();
    slint_window.dispatch_event(SlintEvent::KeyPressed { text: text.into() });
    slint_window.dispatch_event(SlintEvent::KeyReleased { text: text.into() });
    EventResult::PreventDefault
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::replacement;

    #[test]
    fn only_a_different_fresh_text_replaces_the_key_text() {
        let fresh = |text: &str| Some((text.to_owned(), Instant::now()));
        assert_eq!(replacement(fresh("，"), Some("<")), Some("，".to_owned()));
        assert_eq!(replacement(fresh("，"), None), Some("，".to_owned()));
        assert_eq!(replacement(fresh("a"), Some("a")), None, "一般打字不動");
        assert_eq!(replacement(None, Some("a")), None);
        let stale = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        assert_eq!(replacement(Some(("，".to_owned(), stale)), Some("<")), None, "太久以前的不算");
    }
}
