//! 網頁元件本身，多處理鍵盤快捷鍵。
//! 拷貝、貼上等快捷鍵在這裡直接交給網頁，不靠選單列的「編輯」：選單列只在網頁元件不處理時才收得到。

use std::cell::RefCell;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send, msg_send_id, mutability, sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSResponder, NSView};
use objc2_foundation::{CGPoint, CGRect, CGSize, MainThreadMarker};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

use super::Frame;
use am_ime::command;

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

/// 一組 Cmd 快捷鍵：小寫的字、有沒有 Shift、有沒有 Option
pub type Combo = (char, bool, bool);

thread_local! {
    /// 要轉交給主程式的：在哪裡都能用的，與看網頁時才用的。一開始是預設的那幾個
    static FORWARDED: RefCell<(Vec<Combo>, Vec<Combo>)> = RefCell::new((
        vec![('k', false, false), ('p', false, false), ('f', true, false), ('d', false, true)],
        vec![('l', false, false), ('r', false, false), ('[', false, false), (']', false, false)],
    ));
}

/// 使用者改了快捷鍵。不在裡面的由網頁、終端機自己處理，再來才輪到選單列
pub fn forward(everywhere: Vec<Combo>, page: Vec<Combo>) {
    FORWARDED.set((everywhere, page));
}

/// `key` 是小寫字母。終端機的全選與拷貝由它自己處理（`assets/terminal.js`），網頁元件看不到選了什麼
fn shortcut(terminal: bool, key: &str, shift: bool, option: bool) -> Option<Shortcut> {
    let combo = key.chars().next().map(|letter| (letter, shift, option));
    let ours = FORWARDED.with_borrow(|(everywhere, page)| {
        combo.is_some_and(|one| everywhere.contains(&one) || (!terminal && page.contains(&one)))
    });
    match (key, shift, option) {
        _ if ours => Some(Shortcut::App),
        ("v", false, false) => Some(Shortcut::Edit(sel!(paste:))),
        _ if terminal => None,
        ("c", false, false) => Some(Shortcut::Edit(sel!(copy:))),
        ("x", false, false) => Some(Shortcut::Edit(sel!(cut:))),
        ("a", false, false) => Some(Shortcut::Edit(sel!(selectAll:))),
        ("z", again, false) => Some(Shortcut::Undo { again }),
        _ => None,
    }
}

declare_class!(
    pub struct Page;

    // SAFETY: 只多覆寫一個方法，欄位只有一個布林；WKWebView 可以繼承，只能在主執行緒上用
    unsafe impl ClassType for Page {
        #[inherits(NSView, NSResponder, NSObject)]
        type Super = WKWebView;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "AgentManagementWebPage";
    }

    impl DeclaredClass for Page {
        // 是終端機，不是一般網頁
        type Ivars = bool;
    }

    unsafe impl Page {
        #[method(performKeyEquivalent:)]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            self.handle(event) || self.forward(event)
        }
    }
);

impl Page {
    #[expect(unsafe_code, reason = "呼叫 WKWebView 的初始化方法")]
    pub fn new(thread: MainThreadMarker, configuration: &WKWebViewConfiguration, terminal: bool) -> Retained<Self> {
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
        let this = thread.alloc::<Self>().set_ivars(terminal);
        // SAFETY: 簽章跟 WKWebView 的 initWithFrame:configuration: 一致
        unsafe { msg_send_id![super(this), initWithFrame: frame, configuration: configuration] }
    }

    /// 放到這個位置；`None` 是藏起來，原本在裡面的鍵盤焦點還給視窗
    #[expect(unsafe_code, reason = "移動、顯示與隱藏自己的 view")]
    pub fn place(&self, frame: Option<Frame>) {
        let Some(frame) = frame else {
            if !self.hidden() {
                self.release_focus();
                self.setHidden(true);
            }
            return;
        };
        let origin = CGPoint::new(f64::from(frame.x), f64::from(frame.y));
        let size = CGSize::new(f64::from(frame.width).max(0.0), f64::from(frame.height).max(0.0));
        let wanted = CGRect::new(origin, size);
        if self.frame() != wanted {
            // SAFETY: 在主執行緒上；winit 的 view 原點在左上角（`isFlipped`），跟 Slint 一樣
            unsafe { self.setFrame(wanted) };
        }
        if self.hidden() {
            self.setHidden(false);
        }
    }

    /// 從視窗上拿掉
    #[expect(unsafe_code, reason = "從視窗上拿掉自己加的 view")]
    pub fn remove(&self) {
        self.place(None);
        // SAFETY: 在主執行緒上，是自己加上去的
        unsafe {
            self.stopLoading();
            self.removeFromSuperview();
        }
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

    pub fn take_focus(&self) {
        if let Some(window) = self.window() {
            window.makeFirstResponder(Some(self));
        }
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
        let (flags, code) = unsafe { (event.modifierFlags(), event.keyCode()) };
        let held = |flag| flags.contains(flag);
        if !held(NSEventModifierFlags::NSEventModifierFlagCommand)
            || held(NSEventModifierFlags::NSEventModifierFlagControl)
            || !self.has_focus()
        {
            return false;
        }
        // 照按住 Cmd 時的排列：「Dvorak - QWERTY ⌘」這類配置跟平常打字的不一樣
        let key = command::letter(code).map_or_default(String::from);
        let shift = held(NSEventModifierFlags::NSEventModifierFlagShift);
        match shortcut(*self.ivars(), &key, shift, held(NSEventModifierFlags::NSEventModifierFlagOption)) {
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
            assert_eq!(shortcut(false, key, shift, option), expected, "{key} {shift} {option}");
        }
    }

    #[test]
    fn a_terminal_keeps_everything_but_paste_and_the_shortcuts_that_work_everywhere() {
        assert_eq!(shortcut(true, "v", false, false), Some(Shortcut::Edit(sel!(paste:))));
        assert_eq!(shortcut(true, "k", false, false), Some(Shortcut::App));
        for key in ["a", "c", "l", "r", "z", "["] {
            assert_eq!(shortcut(true, key, false, false), None, "{key}");
        }
    }
}
