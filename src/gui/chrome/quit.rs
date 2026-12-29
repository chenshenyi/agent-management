//! 結束 App（Cmd+Q、Dock 的「結束」、關掉視窗）：內建終端機還有程式在跑就先問，並存好設定頁打到一半的欄位。
//! winit 的 app delegate 沒有 `applicationShouldTerminate:`，`AppKit` 會直接結束行程、不回到 `run` 之後，所以補上這個方法。

use std::cell::RefCell;
use std::ffi::c_char;
use std::mem;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{ffi, sel};
use slint::{CloseRequestResponse, ComponentHandle as _};

use crate::gui::dialogs::{Confirm, ask_confirm};
use crate::gui::ui::AppWindow;
use crate::gui::{Gui, settings, terminal};
use am_core::locale::tr;

/// `NSApplicationTerminateReply`
const CANCEL: usize = 0;
const NOW: usize = 1;
/// winit 給 `NSApplication` 的 delegate
const DELEGATE: &str = "WinitApplicationDelegate";

type ShouldTerminate = extern "C" fn(&AnyObject, Sel, *const AnyObject) -> usize;

thread_local! {
    /// `AppKit` 只在主執行緒問，視窗也只在那裡
    static SHOWN: RefCell<Weak<Gui>> = const { RefCell::new(Weak::new()) };
}

/// 可不可以直接結束；不行時已經開了詢問
pub fn allowed(gui: &Gui) -> bool {
    let Some(window) = gui.window.upgrade() else {
        return true;
    };
    if terminal::busy(gui) == 0 {
        settings::flush(gui, &window);
        return true;
    }
    window.window().set_minimized(false);
    let body = tr("Agents in the background keep running.");
    ask_confirm(gui, &window, [tr("Quit"), body, &terminal::warning(gui), tr("Quit")], Confirm::Quit);
    false
}

/// 使用者確認過了
pub fn now(gui: &Gui) {
    if let Err(error) = slint::quit_event_loop() {
        gui.say(&error.to_string());
    }
}

extern "C" fn should_terminate(_delegate: &AnyObject, _command: Sel, _sender: *const AnyObject) -> usize {
    let gui = SHOWN.with(|shown| shown.borrow().upgrade());
    if gui.is_none_or(|gui| allowed(&gui)) { NOW } else { CANCEL }
}

#[expect(unsafe_code, reason = "在 winit 的 delegate 類別上補一個 Objective-C 方法")]
fn install() {
    static ADDED: OnceLock<bool> = OnceLock::new();
    let Some(class) = AnyClass::get(DELEGATE) else {
        return;
    };
    ADDED.get_or_init(|| {
        // 回傳 NSUInteger，參數是 self、_cmd、NSApplication
        let types: *const c_char = c"Q@:@".as_ptr();
        let class: *const AnyClass = class;
        // SAFETY: 類別已經註冊、活到行程結束；實作的簽章與型別字串都是 (id, SEL, id) -> NSUInteger。
        // 類別原本就有這個方法時只回傳 false，不會蓋掉
        unsafe {
            let ours: Imp = mem::transmute::<ShouldTerminate, Imp>(should_terminate);
            ffi::class_addMethod(class.cast_mut().cast(), sel!(applicationShouldTerminate:).as_ptr(), Some(ours), types)
                != ffi::NO
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    SHOWN.with(|shown| shown.replace(Rc::downgrade(gui)));
    install();
    let closing = Rc::downgrade(gui);
    window.window().on_close_requested(move || {
        if closing.upgrade().is_none_or(|shown| allowed(&shown)) {
            CloseRequestResponse::HideWindow
        } else {
            CloseRequestResponse::KeepWindowShown
        }
    });
}
