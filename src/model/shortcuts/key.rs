//! 一組快捷鍵的寫法：一律含 Cmd，可以加 Shift、Option，再一個字母、數字或符號。

use std::fmt::{self, Display, Formatter};

use am_core::locale::tr;
use am_core::trf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// 小寫；照按住 Cmd 時的鍵盤配置
    pub letter: char,
    pub shift: bool,
    pub option: bool,
}

pub const fn command(letter: char) -> Key {
    Key { letter, shift: false, option: false }
}

pub const fn shifted(letter: char) -> Key {
    Key { letter, shift: true, option: false }
}

pub const fn optional(letter: char) -> Key {
    Key { letter, shift: false, option: true }
}

impl Display for Key {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let shift = if self.shift { "Shift+" } else { "" };
        let option = if self.option { "Option+" } else { "" };
        write!(f, "{shift}Cmd+{option}{}", self.letter.to_ascii_uppercase())
    }
}

impl Key {
    /// 能不能拿來當快捷鍵
    pub fn checked(self) -> Result<Self, String> {
        if !self.letter.is_ascii_graphic() {
            return Err(tr("Use a letter, a digit or a punctuation mark").to_owned());
        }
        // 按住 Shift 的符號在每種鍵盤配置上不一樣
        if self.shift && !self.letter.is_ascii_alphabetic() {
            return Err(tr("With Shift, only letters can be used").to_owned());
        }
        Ok(Self { letter: self.letter.to_ascii_lowercase(), ..self })
    }

    /// `Cmd+K`、`Shift+Cmd+F`：修飾鍵的順序與大小寫都不拘
    pub fn parse(text: &str) -> Result<Self, String> {
        let wrong = || trf!("Not a shortcut: {text}. Write it like Cmd+K or Shift+Cmd+F", text);
        let mut found = command(' ');
        let mut held = false;
        let text = text.trim();
        // 最後一個字本身可以是 `+`
        let at = text.char_indices().next_back().map(|(at, _)| at).ok_or_else(wrong)?;
        let (before, letter) = text.split_at(at);
        for part in before.strip_suffix('+').ok_or_else(wrong)?.split('+') {
            match part.trim().to_ascii_lowercase().as_str() {
                "cmd" | "command" => held = true,
                "shift" => found.shift = true,
                "option" | "alt" => found.option = true,
                _ => return Err(wrong()),
            }
        }
        found.letter = letter.chars().next().ok_or_else(wrong)?;
        if held { found.checked() } else { Err(wrong()) }
    }
}

#[cfg(test)]
mod tests {
    use super::{Key, command, optional, shifted};

    #[test]
    fn what_is_written_reads_back() {
        for key in [command('k'), shifted('f'), optional('d'), command('['), command('+'), command(',')] {
            assert_eq!(Key::parse(&key.to_string()), Ok(key));
        }
        assert_eq!(Key::parse("cmd+shift+F"), Ok(shifted('f')));
        assert_eq!(Key { option: true, ..shifted('z') }.to_string(), "Shift+Cmd+Option+Z");
        for wrong in ["", "K", "Shift+K", "Ctrl+Cmd+K", "Cmd+", "Cmd+Enter", "Cmd+ㄎ", "Shift+Cmd+["] {
            assert!(Key::parse(wrong).is_err(), "{wrong}");
        }
    }
}
