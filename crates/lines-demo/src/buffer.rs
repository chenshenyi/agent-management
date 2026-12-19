//! 示範用的文字緩衝區：吃 `Lines` 的輸入事件，交出看得到的那幾行與游標。

use std::collections::VecDeque;

use am_lines::{Cursor, Event, Key, Span, Style, width};

#[derive(Debug)]
pub struct Buffer {
    lines: VecDeque<Line>,
    row: usize,
    /// 游標在這一行的第幾個字（不是第幾格）
    index: usize,
    /// 畫面最上面是第幾行、畫面放得下幾行
    top: usize,
    height: usize,
}

#[derive(Debug, Default)]
struct Line {
    text: String,
    /// 輸出的行帶顏色；改過就變回素色
    spans: Option<Vec<Span>>,
}

impl Line {
    fn plain(text: &str) -> Self {
        Self { text: text.to_owned(), spans: None }
    }
}

impl Buffer {
    pub fn new(first: &str) -> Self {
        let lines = VecDeque::from([Line::plain(first), Line::default()]);
        Self { lines, row: 1, index: 0, top: 0, height: 1 }
    }

    pub fn line(&self, row: usize) -> &str {
        self.lines.get(row).map_or("", |line| line.text.as_str())
    }

    /// 看得到的那幾行
    pub fn visible(&self) -> impl Iterator<Item = Vec<Span>> {
        self.lines.iter().skip(self.top).take(self.height).map(|line| {
            line.spans.clone().unwrap_or_else(|| vec![Span { text: line.text.clone(), style: Style::default() }])
        })
    }

    /// 游標在畫面上的位置；捲出畫面時是 `None`
    pub fn visible_cursor(&self) -> Option<Cursor> {
        let cursor = self.cursor();
        let row = cursor.row.checked_sub(self.top).filter(|row| *row < self.height)?;
        Some(Cursor { row, ..cursor })
    }

    /// 捲到看得見游標
    fn follow(&mut self) {
        self.top = self.top.min(self.row).max(self.row.saturating_add(1).saturating_sub(self.height));
    }

    fn scroll(&mut self, lines: i32) {
        let last = self.lines.len().saturating_sub(self.height);
        let amount = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
        let moved = if lines < 0 { self.top.saturating_sub(amount) } else { self.top.saturating_add(amount) };
        self.top = moved.min(last);
    }

    pub fn cursor(&self) -> Cursor {
        let before: String = self.line(self.row).chars().take(self.index).collect();
        Cursor { row: self.row, column: width(&before) }
    }

    /// 插在游標那一行上面的輸出；游標跟著原本那一行走。原本看得到游標就繼續跟，往回捲了就停在原地
    pub fn append_above(&mut self, spans: Vec<Span>) {
        let following = self.visible_cursor().is_some();
        let text = spans.iter().map(|span| span.text.as_str()).collect();
        self.lines.insert(self.row, Line { text, spans: Some(spans) });
        self.row = self.row.saturating_add(1);
        if following {
            self.follow();
        }
    }

    /// 只留最後 `keep` 行
    pub fn trim(&mut self, keep: usize) {
        let extra = self.lines.len().saturating_sub(keep).min(self.row);
        drop(self.lines.drain(..extra));
        self.row = self.row.saturating_sub(extra);
        self.top = self.top.saturating_sub(extra);
    }

    fn length(&self) -> usize {
        self.line(self.row).chars().count()
    }

    fn offset(line: &str, index: usize) -> usize {
        line.char_indices().nth(index).map_or(line.len(), |(offset, _)| offset)
    }

    fn insert(&mut self, text: &str) {
        let index = self.index;
        if let Some(line) = self.lines.get_mut(self.row) {
            line.spans = None;
            line.text.insert_str(Self::offset(&line.text, index), text);
            self.index = index.saturating_add(text.chars().count());
        }
    }

    fn split(&mut self) {
        let index = self.index;
        if let Some(line) = self.lines.get_mut(self.row) {
            line.spans = None;
            let rest = line.text.split_off(Self::offset(&line.text, index));
            self.row = self.row.saturating_add(1);
            self.lines.insert(self.row, Line { text: rest, spans: None });
            self.index = 0;
        }
    }

    /// 刪掉游標後面的字；行尾時把下一行接上來
    fn delete(&mut self) {
        if self.index < self.length() {
            let index = self.index;
            if let Some(line) = self.lines.get_mut(self.row) {
                line.spans = None;
                line.text.remove(Self::offset(&line.text, index));
            }
        } else if let Some(next) = self.lines.remove(self.row.saturating_add(1))
            && let Some(line) = self.lines.get_mut(self.row)
        {
            line.spans = None;
            line.text.push_str(&next.text);
        }
    }

    fn left(&mut self) -> bool {
        if self.index > 0 {
            self.index = self.index.saturating_sub(1);
        } else if self.row > 0 {
            self.row = self.row.saturating_sub(1);
            self.index = self.length();
        } else {
            return false;
        }
        true
    }

    fn right(&mut self) {
        if self.index < self.length() {
            self.index = self.index.saturating_add(1);
        } else if self.row.saturating_add(1) < self.lines.len() {
            self.row = self.row.saturating_add(1);
            self.index = 0;
        }
    }

    fn move_to(&mut self, row: usize, column: usize) {
        self.row = row.min(self.lines.len().saturating_sub(1));
        let mut used = 0;
        self.index = self
            .line(self.row)
            .chars()
            .take_while(|character| {
                used += width(character.encode_utf8(&mut [0; 4]));
                used <= column
            })
            .count();
    }

    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::Scroll { lines } => return self.scroll(*lines),
            Event::Resize { rows, .. } => self.height = (*rows).max(1),
            Event::Text(text) => self.insert(text),
            Event::Click { row, column } => self.move_to(self.top.saturating_add(*row), *column),
            Event::Key(key, _) => match key {
                Key::Enter => self.split(),
                Key::Backspace => {
                    if self.left() {
                        self.delete();
                    }
                }
                Key::Delete => self.delete(),
                Key::Tab => self.insert("    "),
                Key::Left => {
                    self.left();
                }
                Key::Right => self.right(),
                Key::Up => self.move_to(self.row.saturating_sub(1), self.cursor().column),
                Key::Down => self.move_to(self.row.saturating_add(1), self.cursor().column),
                Key::Home | Key::Control('a') => self.index = 0,
                Key::End | Key::Control('e') => self.index = self.length(),
                Key::PageUp => return self.scroll(-i32::try_from(self.height).unwrap_or(i32::MAX)),
                Key::PageDown => return self.scroll(i32::try_from(self.height).unwrap_or(i32::MAX)),
                Key::Escape | Key::Control(_) => {}
            },
        }
        // 打字、移游標、改大小之後看得見游標
        self.follow();
    }
}

#[cfg(test)]
mod tests {
    use am_lines::{Event, Key, Modifiers, Span, Style};

    use super::Buffer;

    #[test]
    fn editing_keeps_the_cursor_on_cell_boundaries() {
        let mut buffer = Buffer::new("標題");
        buffer.apply(&Event::Resize { columns: 80, rows: 10 });
        let press = |key| Event::Key(key, Modifiers::default());
        buffer.apply(&Event::Text("中a文".to_owned()));
        assert_eq!(buffer.cursor().column, 5);
        buffer.apply(&press(Key::Left));
        buffer.apply(&press(Key::Enter));
        assert_eq!((buffer.line(1), buffer.line(2)), ("中a", "文"));
        buffer.apply(&press(Key::Backspace));
        assert_eq!((buffer.line(1), buffer.cursor().column), ("中a文", 3));
        // 點在全形字的右半格，游標停在它前面
        buffer.apply(&Event::Click { row: 1, column: 1 });
        assert_eq!(buffer.cursor().column, 0);
        buffer.apply(&press(Key::Delete));
        assert_eq!(buffer.line(1), "a文");
    }

    #[test]
    fn output_is_followed_until_the_user_scrolls_back() {
        let mut buffer = Buffer::new("標題");
        buffer.apply(&Event::Resize { columns: 80, rows: 3 });
        let output = |target: &mut Buffer, text: &str| {
            target.append_above(vec![Span { text: text.to_owned(), style: Style::default() }]);
        };
        let shown = |target: &Buffer| -> Vec<String> {
            target.visible().map(|spans| spans.iter().map(|span| span.text.as_str()).collect()).collect()
        };
        for text in ["1", "2", "3"] {
            output(&mut buffer, text);
        }
        assert_eq!(shown(&buffer), ["2", "3", ""]);
        buffer.apply(&Event::Scroll { lines: -2 });
        output(&mut buffer, "4");
        assert_eq!(shown(&buffer), ["標題", "1", "2"], "往回看時畫面不動");
        assert_eq!(buffer.visible_cursor(), None);
        // 打字就回到游標
        buffer.apply(&Event::Text("x".to_owned()));
        assert_eq!(shown(&buffer), ["3", "4", "x"]);
        buffer.trim(2);
        assert_eq!(shown(&buffer), ["4", "x"]);
    }
}
