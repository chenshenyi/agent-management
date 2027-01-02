//! 系統內建的鍵盤配置按住 Cmd 時各給什麼字母。不必啟用那些配置，也不會換掉使用者正在用的。

use std::ffi::{c_long, c_void};
use std::ptr::null;

use am_ime::command::{held_with_command, letter};
use objc2_foundation::NSString;

#[link(name = "Carbon", kind = "framework")]
#[expect(unsafe_code, reason = "列出鍵盤配置的函式只有 C 的介面")]
unsafe extern "C" {
    static kTISPropertyInputSourceID: *const c_void;
    fn TISCreateInputSourceList(properties: *const c_void, all: u8) -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn CFArrayGetCount(array: *const c_void) -> c_long;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: c_long) -> *const c_void;
}

/// C、V、X、K、S 的位置
const CODES: [u16; 5] = [8, 9, 7, 40, 1];

#[expect(unsafe_code, reason = "呼叫系統的 C 函式")]
fn typed(layout: &str) -> Option<String> {
    // SAFETY: 在主執行緒上；清單沒有放掉，裡面的東西活到行程結束
    unsafe {
        let all = TISCreateInputSourceList(null(), 1);
        let sources = (0..CFArrayGetCount(all)).map(|at| CFArrayGetValueAtIndex(all, at));
        let found = sources.into_iter().find(|one| {
            let id = TISGetInputSourceProperty(*one, kTISPropertyInputSourceID).cast::<NSString>();
            id.as_ref().is_some_and(|id| id.to_string() == format!("com.apple.keylayout.{layout}"))
        })?;
        Some(CODES.iter().filter_map(|code| held_with_command(found, *code)).collect())
    }
}

fn main() {
    // 平常是 Dvorak，按住 Cmd 是 QWERTY
    assert_eq!(typed("DVORAK-QWERTYCMD").as_deref(), Some("cvxks"));
    // 一直都是 Dvorak 的照 Dvorak
    assert_eq!(typed("Dvorak").as_deref(), Some("jkqto"));
    assert_eq!(typed("US").as_deref(), Some("cvxks"));
    // 現在用的配置（含注音這類輸入法）一定查得到英文字母
    assert!(letter(8).is_some_and(|one| one.is_ascii_graphic()));
}
