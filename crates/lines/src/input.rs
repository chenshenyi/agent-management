//! 送回給 plugin 的輸入。

/// 不是打字的按鍵
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// 按著 Control 的字母
    Control(char),
}

/// 按著的修飾鍵；Cmd 開頭的快捷鍵留給主程式，不會送到這裡
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// 打出來的字（輸入法確定後的）
    Text(String),
    Key(Key, Modifiers),
    Click {
        row: usize,
        column: usize,
    },
    /// 滾輪或觸控板捲了幾行；正的是往後（下面）
    Scroll {
        lines: i32,
    },
    /// 畫面放得下幾格幾行
    Resize {
        columns: usize,
        rows: usize,
    },
}

/// 按鍵事件的文字（Slint 的 `Key` 代碼）對到哪個按鍵；一般打字回 `None`，交給輸入框
#[must_use]
pub fn key(text: &str, modifiers: Modifiers) -> Option<Key> {
    let mut characters = text.chars();
    let (first, None) = (characters.next()?, characters.next()) else {
        return None;
    };
    Some(match first {
        '\n' | '\r' => Key::Enter,
        '\u{8}' => Key::Backspace,
        '\u{7f}' => Key::Delete,
        '\t' => Key::Tab,
        '\u{1b}' => Key::Escape,
        '\u{f700}' => Key::Up,
        '\u{f701}' => Key::Down,
        '\u{f702}' => Key::Left,
        '\u{f703}' => Key::Right,
        '\u{f729}' => Key::Home,
        '\u{f72b}' => Key::End,
        '\u{f72c}' => Key::PageUp,
        '\u{f72d}' => Key::PageDown,
        letter if modifiers.control && letter.is_ascii_alphabetic() => Key::Control(letter.to_ascii_lowercase()),
        // 有些後端給的是控制字元（Control+A 是 1）
        code @ '\u{1}'..='\u{1a}' if modifiers.control => {
            Key::Control(char::from(u8::try_from(code).ok()?.saturating_add(b'a' - 1)))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Key, Modifiers, key};

    #[test]
    fn only_special_and_control_keys_bypass_the_input_field() {
        let control = Modifiers { control: true, ..Modifiers::default() };
        let plain = Modifiers::default();
        let cases = [
            ("\n", plain, Some(Key::Enter)),
            ("\u{f700}", plain, Some(Key::Up)),
            ("c", control, Some(Key::Control('c'))),
            ("\u{3}", control, Some(Key::Control('c'))),
            ("c", plain, None),
            ("中", plain, None),
            ("ab", control, None),
            ("", plain, None),
        ];
        for (text, modifiers, expected) in cases {
            assert_eq!(key(text, modifiers), expected, "{text:?} {modifiers:?}");
        }
    }
}
