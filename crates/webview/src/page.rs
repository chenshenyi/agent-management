//! 網頁元件本身，多處理鍵盤快捷鍵。
//! 一般 App 的拷貝、貼上由「編輯」選單送進網頁；這個 App 沒有那個選單（見 `.claude/CLAUDE.md`），所以在這裡送。

use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send, msg_send_id, mutability, sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSResponder, NSView};
use objc2_foundation::{CGPoint, CGRect, CGSize, MainThreadMarker};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

/// 按住 Cmd 的一個鍵要做的事
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shortcut {
    /// 送給有焦點的欄位
    Edit(Sel),
    /// 復原；`again` 是重做
    Undo { again: bool },
    /// 主程式的快捷鍵：交給視窗
    App,
}

/// `key` 是小寫字母
fn shortcut(key: &str, shift: bool, option: bool) -> Option<Shortcut> {
    match (key, shift, option) {
        ("c", false, false) => Some(Shortcut::Edit(sel!(copy:))),
        ("x", false, false) => Some(Shortcut::Edit(sel!(cut:))),
        ("v", false, false) => Some(Shortcut::Edit(sel!(paste:))),
        ("a", false, false) => Some(Shortcut::Edit(sel!(selectAll:))),
        ("z", again, false) => Some(Shortcut::Undo { again }),
        ("k" | "p" | "l" | "r" | "[" | "]", false, false) | ("f", true, false) | ("d", false, true) => {
            Some(Shortcut::App)
        }
        _ => None,
    }
}

declare_class!(
    pub struct Page;

    // SAFETY: 只多覆寫一個方法、沒有自己的欄位；WKWebView 可以繼承，只能在主執行緒上用
    unsafe impl ClassType for Page {
        #[inherits(NSView, NSResponder, NSObject)]
        type Super = WKWebView;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "AgentManagementWebPage";
    }

    impl DeclaredClass for Page {}

    unsafe impl Page {
        #[method(performKeyEquivalent:)]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            self.handle(event) || self.forward(event)
        }
    }
);

impl Page {
    #[expect(unsafe_code, reason = "呼叫 WKWebView 的初始化方法")]
    pub fn new(thread: MainThreadMarker, configuration: &WKWebViewConfiguration) -> Retained<Self> {
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
        let this = thread.alloc::<Self>().set_ivars(());
        // SAFETY: 簽章跟 WKWebView 的 initWithFrame:configuration: 一致
        unsafe { msg_send_id![super(this), initWithFrame: frame, configuration: configuration] }
    }

    #[expect(unsafe_code, reason = "讀 view 的狀態")]
    pub fn hidden(&self) -> bool {
        // SAFETY: 在主執行緒上，沒有副作用的讀取
        unsafe { self.isHidden() }
    }

    /// 鍵盤焦點在網頁裡（焦點在它裡面的子 view 也算）
    #[expect(unsafe_code, reason = "沿著 responder 往上找，只讀")]
    pub fn has_focus(&self) -> bool {
        let mut current = self.window().and_then(|window| window.firstResponder());
        while let Some(responder) = current {
            if Retained::as_ptr(&responder).cast::<AnyObject>() == ptr::from_ref(self).cast::<AnyObject>() {
                return true;
            }
            // SAFETY: 在主執行緒上讀，沒有副作用
            current = unsafe { responder.nextResponder() };
        }
        false
    }

    /// 鍵盤焦點在網頁裡時還給視窗
    #[expect(unsafe_code, reason = "讀 view 的上層")]
    pub fn release_focus(&self) {
        if self.has_focus()
            && let Some(window) = self.window()
            // SAFETY: 在主執行緒上，沒有副作用的讀取
            && let Some(host) = unsafe { self.superview() }
        {
            window.makeFirstResponder(Some(&host));
        }
    }

    #[expect(unsafe_code, reason = "讀按鍵事件、把動作送給有焦點的欄位")]
    fn handle(&self, event: &NSEvent) -> bool {
        // SAFETY: AppKit 在按鍵時傳進來的事件，讀它的欄位沒有副作用
        let (flags, key) = unsafe { (event.modifierFlags(), event.charactersIgnoringModifiers()) };
        let held = |flag| flags.contains(flag);
        if !held(NSEventModifierFlags::NSEventModifierFlagCommand)
            || held(NSEventModifierFlags::NSEventModifierFlagControl)
            || !self.has_focus()
        {
            return false;
        }
        let key = key.map_or_default(|text| text.to_string().to_lowercase());
        let shift = held(NSEventModifierFlags::NSEventModifierFlagShift);
        match shortcut(&key, shift, held(NSEventModifierFlags::NSEventModifierFlagOption)) {
            Some(Shortcut::Undo { again }) => {
                // SAFETY: 在主執行緒上，沒有副作用的讀取
                if let Some(manager) = unsafe { self.undoManager() } {
                    // SAFETY: 在主執行緒上；沒有東西可以復原時什麼都不做
                    unsafe { if again { manager.redo() } else { manager.undo() } };
                }
                true
            }
            // SAFETY: 動作都是 NSResponder 的標準動作，從網頁元件往上找誰會做
            Some(Shortcut::Edit(action)) => unsafe { self.tryToPerform_with(action, None) },
            Some(Shortcut::App) => {
                // SAFETY: 上層是 winit 的 view，照一般按鍵處理
                if let Some(host) = unsafe { self.superview() } {
                    // SAFETY: 同一個按鍵事件原樣交給它
                    unsafe { host.keyDown(event) };
                }
                true
            }
            None => false,
        }
    }

    #[expect(unsafe_code, reason = "沒處理的按鍵交回 WKWebView 原本的實作")]
    fn forward(&self, event: &NSEvent) -> bool {
        // SAFETY: 簽章跟 NSView 的 performKeyEquivalent: 一致
        unsafe { msg_send![super(self), performKeyEquivalent: event] }
    }
}

#[cfg(test)]
mod tests {
    use objc2::sel;

    use super::{Shortcut, shortcut};

    #[test]
    fn editing_goes_to_the_page_and_app_shortcuts_to_the_window() {
        let cases = [
            (("v", false, false), Some(Shortcut::Edit(sel!(paste:)))),
            (("z", true, false), Some(Shortcut::Undo { again: true })),
            (("k", false, false), Some(Shortcut::App)),
            (("d", false, true), Some(Shortcut::App)),
            // 網頁自己的快捷鍵照舊
            (("b", false, false), None),
            (("v", true, false), None),
        ];
        for ((key, shift, option), expected) in cases {
            assert_eq!(shortcut(key, shift, option), expected, "{key} {shift} {option}");
        }
    }
}
