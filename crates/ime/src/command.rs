//! 按住 Cmd 時，一個鍵算哪個字母。winit 給的是「沒按 Cmd 時」的字母，但有的鍵盤配置按住 Cmd 會換成另一種排列
//! （Dvorak - QWERTY ⌘：平常是 Dvorak，按住 Cmd 是 QWERTY），選單列比對的也是換過的。這裡照系統的配置自己查。

use std::ffi::c_void;

use slint::SharedString;
use slint::platform::WindowEvent as SlintEvent;
use slint::winit_030::EventResult;
use slint::winit_030::winit::event::{ElementState, KeyEvent, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, ModifiersState};
use slint::winit_030::winit::platform::scancode::PhysicalKeyExtScancode as _;

type Source = *const c_void;

#[link(name = "Carbon", kind = "framework")]
#[expect(unsafe_code, reason = "系統查鍵盤配置的函式只有 C 的介面")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> Source;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Source;
    fn TISGetInputSourceProperty(source: Source, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        capacity: usize,
        length: *mut usize,
        text: *mut u16,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
#[expect(unsafe_code, reason = "讀與放掉上面那些函式給的物件")]
unsafe extern "C" {
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(object: *const c_void);
}

/// `kUCKeyActionDisplay`、`kUCKeyTranslateNoDeadKeysMask`、`cmdKey >> 8`
const DISPLAY: u16 = 3;
const NO_DEAD_KEYS: u32 = 1;
const COMMAND: u32 = 1;

/// 這個配置按住 Cmd 時，這個鍵的英文字母或符號；不是英文的（注音）是 `None`
///
/// # Safety
///
/// `source` 是空的，或是還沒放掉的 `TISInputSource`；只能在主執行緒呼叫。
#[expect(unsafe_code, reason = "呼叫系統的 C 函式")]
pub unsafe fn held_with_command(source: Source, code: u16) -> Option<char> {
    if source.is_null() {
        return None;
    }
    let mut text = [0_u16; 8];
    let (mut dead, mut length) = (0_u32, 0_usize);
    // SAFETY: `source` 由呼叫的人保證；配置資料跟著它活著，緩衝區的大小照實傳
    let status = unsafe {
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        if data.is_null() {
            return None;
        }
        UCKeyTranslate(
            CFDataGetBytePtr(data),
            code,
            DISPLAY,
            COMMAND,
            u32::from(LMGetKbdType()),
            NO_DEAD_KEYS,
            &raw mut dead,
            text.len(),
            &raw mut length,
            text.as_mut_ptr(),
        )
    };
    let typed = String::from_utf16_lossy(text.get(..length)?);
    let first = typed.chars().next().filter(char::is_ascii_graphic)?;
    (status == 0).then(|| first.to_ascii_lowercase())
}

/// 現在的鍵盤配置按住 Cmd 時，這個鍵（`NSEvent` 的 `keyCode`）是哪個字（小寫）。
/// 輸入法作用中、配置給的不是英文時，用最近一個打得出英文的配置。只能在主執行緒呼叫
#[must_use]
#[expect(unsafe_code, reason = "呼叫系統的 C 函式")]
pub fn letter(code: u16) -> Option<char> {
    let ask = |copy: unsafe extern "C" fn() -> Source| {
        // SAFETY: 拿到的物件用完才放掉；視窗事件與按鍵都在主執行緒上
        unsafe {
            let source = copy();
            let found = held_with_command(source, code);
            if !source.is_null() {
                CFRelease(source);
            }
            found
        }
    };
    ask(TISCopyCurrentKeyboardLayoutInputSource).or_else(|| ask(TISCopyCurrentASCIICapableKeyboardLayoutInputSource))
}

/// 按住 Cmd（沒按 Control）時按下的字；查不到就用 winit 給的
#[must_use]
pub fn typed(key: &KeyEvent, held: ModifiersState) -> Option<char> {
    if !held.super_key() || held.control_key() {
        return None;
    }
    let Key::Character(logical) = &key.logical_key else {
        return None;
    };
    let code = key.physical_key.to_scancode().and_then(|code| u16::try_from(code).ok());
    code.and_then(letter).or_else(|| logical.chars().next().filter(char::is_ascii_graphic))
}

/// 送給畫面的字要換成什麼；跟 winit 給的一樣就不用換
fn corrected(typed: char, logical: &str, shift: bool) -> Option<SharedString> {
    // 按住 Shift 的符號 winit 給的是上面那一個，照它的
    if shift && !typed.is_ascii_alphabetic() {
        return None;
    }
    let text = if shift { typed.to_ascii_uppercase() } else { typed };
    (!logical.eq_ignore_ascii_case(typed.encode_utf8(&mut [0; 4]))).then(|| text.into())
}

/// 按住 Cmd 的字母跟 winit 給的不一樣時，換成對的再送（原本的按鍵事件不再往下送）
pub fn filter(window: &slint::Window, event: &WindowEvent, held: ModifiersState) -> EventResult {
    let WindowEvent::KeyboardInput { event: key, .. } = event else {
        return EventResult::Propagate;
    };
    let (Some(typed), Key::Character(logical)) = (typed(key, held), &key.logical_key) else {
        return EventResult::Propagate;
    };
    let Some(text) = corrected(typed, logical, held.shift_key()) else {
        return EventResult::Propagate;
    };
    window.dispatch_event(match key.state {
        ElementState::Pressed if key.repeat => SlintEvent::KeyPressRepeated { text },
        ElementState::Pressed => SlintEvent::KeyPressed { text },
        ElementState::Released => SlintEvent::KeyReleased { text },
    });
    EventResult::PreventDefault
}

#[cfg(test)]
mod tests {
    use super::corrected;

    #[test]
    fn only_a_different_letter_is_sent_again() {
        // Dvorak - QWERTY ⌘：C 的位置平常是 j
        assert_eq!(corrected('c', "j", false).as_deref(), Some("c"));
        assert_eq!(corrected('z', ":", true).as_deref(), Some("Z"));
        assert_eq!(corrected('[', "{", true), None);
        assert_eq!(corrected('c', "c", false), None);
        assert_eq!(corrected('z', "Z", true), None, "大小寫照原本的");
        assert_eq!(corrected('s', "ㄋ", false).as_deref(), Some("s"), "注音");
    }
}
