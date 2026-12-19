//! `Lines` 畫面元件的資料：plugin 交出帶樣式的行與游標，主程式畫出來並把輸入送回來。不依賴 Slint。
//!
//! 畫面是等寬的格子：半形字一格、全形字兩格。元件只畫看得到的那幾行，歷史與捲到哪裡由交資料的一方管
//! （終端機模擬器本來就這樣給）。

mod input;

pub use input::{Event, Key, Modifiers, key};

use unicode_width::UnicodeWidthChar as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// 一段字的樣子；顏色 `None` 是照佈景主題
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub foreground: Option<Rgb>,
    pub background: Option<Rgb>,
    pub bold: bool,
}

/// 同一種樣子的一段字
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// 游標位置：畫面上第幾行、第幾格（都從 0 起算）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
}

/// 畫面上的一段：從第幾格開始、占幾格
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub column: usize,
    pub cells: usize,
    pub text: String,
    pub style: Style,
}

/// 這段字占幾格
#[must_use]
pub fn width(text: &str) -> usize {
    text.chars().map(|one| one.width().unwrap_or_default()).sum()
}

/// 一行排成畫面上的段。半形字連在一起畫；全形字各自一段、固定占兩格，字型的實際寬度不影響後面的位置。
/// 組合字元跟著前一個字；控制字元不畫
#[must_use]
pub fn runs(line: &[Span]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut column = 0_usize;
    for span in line {
        // 這一段還能不能把下一個半形字接上去（換樣式或全形字之後不能）
        let mut open = false;
        for character in span.text.chars() {
            let Some(cells) = character.width() else {
                continue;
            };
            match runs.last_mut() {
                Some(last) if cells == 0 || (cells == 1 && open) => {
                    last.text.push(character);
                    last.cells = last.cells.saturating_add(cells);
                }
                _ if cells == 0 => continue,
                _ => runs.push(Run { column, cells, text: character.to_string(), style: span.style }),
            }
            if cells > 0 {
                open = cells == 1;
            }
            column = column.saturating_add(cells);
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::{Span, Style, runs, width};

    #[test]
    fn wide_characters_take_two_cells_and_keep_their_own_run() {
        let span = |text: &str| Span { text: text.to_owned(), style: Style::default() };
        let bold = Span { text: "cd".to_owned(), style: Style { bold: true, ..Style::default() } };
        let placed: Vec<_> = runs(&[span("ab中，e\u{301}\u{7}f"), bold])
            .into_iter()
            .map(|run| (run.column, run.cells, run.text))
            .collect();
        let expected = [(0, 2, "ab"), (2, 2, "中"), (4, 2, "，"), (6, 2, "e\u{301}f"), (8, 2, "cd")]
            .map(|(column, cells, text)| (column, cells, text.to_owned()));
        assert_eq!(placed, expected);
        assert_eq!(width("a中"), 3);
        assert_eq!(runs(&[span("\u{301}")]), []);
    }
}
