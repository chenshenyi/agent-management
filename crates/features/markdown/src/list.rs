//! 清單攤平成一塊一塊：每塊帶著它在第幾層、符號欄與符號，畫面排成兩欄，折行才會對齊第一個字。
//! 項目裡的內容去掉縮排後照一般的切法再切一次，裡面的程式碼、引用與子清單自然跟著縮在項目底下。

use std::ops::Range;

use pulldown_cmark::{Event, Tag, TagEnd};

use crate::{Block, blocks_at};

/// 超過這個層數的清單照原文給畫面解析
pub const DEEPEST: usize = 8;
/// 清單攤平超過這麼多塊，整份照原文給畫面解析：每塊都是畫面上的元件，上千個時開啟與重畫明顯變慢；
/// 每塊又比原文的一行高，回覆卡片超過繪圖上限時邊緣變黑（500 項會，350 項不會）
pub const MOST: usize = 300;

/// 符號那一欄要多寬；同一個清單的項目用同一種，內容才對得齊
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Bullet,
    Task,
    /// 最寬的編號有幾位數
    Number(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Bullet,
    Number(u64),
    /// 勾了沒有
    Task(bool),
}

/// 一塊在清單裡的位置
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// 外面各層清單的符號欄，最外層在前
    pub outer: Vec<Column>,
    pub column: Column,
    /// 項目的第一塊才有
    pub marker: Option<Marker>,
}

/// 正在收的清單
pub struct Listing {
    start: Option<u64>,
    /// 子清單的層數
    nested: usize,
    /// 直接的各項在原文的範圍
    items: Vec<Range<usize>>,
}

impl Listing {
    pub const fn new(start: Option<u64>) -> Self {
        Self { start, nested: 0, items: Vec::new() }
    }

    /// 收一個事件；`true` 是這個清單結束了
    pub fn take(&mut self, event: &Event<'_>, range: Range<usize>) -> bool {
        match event {
            Event::Start(Tag::List(_)) => self.nested = self.nested.saturating_add(1),
            Event::End(TagEnd::List(_)) => {
                let Some(nested) = self.nested.checked_sub(1) else {
                    return true;
                };
                self.nested = nested;
            }
            Event::Start(Tag::Item) if self.nested == 0 => self.items.push(range),
            Event::Start(_)
            | Event::End(_)
            | Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::TaskListMarker(_) => {}
        }
        false
    }

    /// `level` 是這個清單在第幾層（從 0 起算）
    pub fn blocks(self, source: &str, level: usize) -> Vec<Block> {
        let items: Vec<(Option<bool>, String)> = self
            .items
            .iter()
            .map(|range| {
                let content = content(source, range);
                if self.start.is_none() { task(content) } else { (None, content) }
            })
            .collect();
        let column = match self.start {
            Some(start) => {
                let last = start.saturating_add(u64::try_from(items.len().saturating_sub(1)).unwrap_or_default());
                Column::Number(u8::try_from(last.to_string().len()).unwrap_or(u8::MAX))
            }
            None if items.iter().any(|(done, _)| done.is_some()) => Column::Task,
            None => Column::Bullet,
        };
        let mut found = Vec::new();
        let mut number = self.start.unwrap_or_default();
        for (done, content) in items {
            let marker = match (self.start, done) {
                (Some(_), _) => Marker::Number(number),
                (None, Some(done)) => Marker::Task(done),
                (None, None) => Marker::Bullet,
            };
            number = number.saturating_add(1);
            item(&mut found, blocks_at(&content, level.saturating_add(1)), column, marker);
        }
        found
    }
}

/// 一項切出來的各塊放進清單：第一塊帶符號，子清單多記一層
fn item(found: &mut Vec<Block>, inner: Vec<Block>, column: Column, marker: Marker) {
    let place = |first| Place { outer: Vec::new(), column, marker: first };
    let mut marker = Some(marker);
    // 空的項目、或一開頭就是子清單：符號自己佔一行
    if matches!(inner.first(), None | Some(Block::Listed(..))) {
        found.push(Block::Listed(place(marker.take()), Box::new(Block::Text(String::new()))));
    }
    for block in inner {
        found.push(match block {
            Block::Listed(mut below, block) => {
                below.outer.insert(0, column);
                Block::Listed(below, block)
            }
            other @ (Block::Text(_)
            | Block::Heading(..)
            | Block::Code(..)
            | Block::Table(_)
            | Block::Quote(_)
            | Block::Rule) => Block::Listed(place(marker.take()), Box::new(other)),
        });
    }
}

/// 開頭的勾選框與後面的內容
fn task(content: String) -> (Option<bool>, String) {
    for (mark, done) in [("[ ]", false), ("[x]", true), ("[X]", true), ("☐", false), ("☑", true)] {
        if let Some(rest) = content.strip_prefix(mark)
            && rest.chars().next().is_none_or(char::is_whitespace)
        {
            return (Some(done), rest.trim_start_matches([' ', '\t']).to_owned());
        }
    }
    (None, content)
}

/// 前面的空白佔幾欄（tab 到下一個 4 的倍數）
fn columns(text: &str, from: usize) -> usize {
    text.chars().fold(from, after)
}

const fn after(column: usize, one: char) -> usize {
    if one == '\t' { column.next_multiple_of(4) + if column.is_multiple_of(4) { 4 } else { 0 } } else { column + 1 }
}

/// 拿掉最多到第 `column` 欄的縮排
fn dedented(line: &str, column: usize) -> &str {
    let mut at = 0;
    for (index, one) in line.char_indices() {
        if at >= column || !matches!(one, ' ' | '\t') {
            return line.get(index..).unwrap_or_default();
        }
        at = after(at, one);
    }
    ""
}

/// 一項去掉符號與內容縮排後的原文
fn content(source: &str, range: &Range<usize>) -> String {
    let before = source.get(..range.start).unwrap_or_default();
    let line = before.rfind('\n').map_or(0, |at| at + 1);
    let item = source.get(range.clone()).unwrap_or_default();
    let digits = item.len() - item.trim_start_matches(|one: char| one.is_ascii_digit()).len();
    // 符號是 `-`、`*`、`+`，或數字接 `.`、`)`，都是 ASCII
    let marker = digits + 1;
    let rest = item.get(marker..).unwrap_or_default();
    let end = columns(source.get(line..range.start).unwrap_or_default(), 0) + marker;
    let space = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let width = columns(rest.get(..space).unwrap_or_default(), end) - end;
    // 空白超過四欄時內容從一格之後算，其餘是內容自己的縮排（程式碼）
    let (column, skip) = if (1..=4).contains(&width) { (end + width, space) } else { (end + 1, space.min(1)) };
    let mut lines = rest.get(skip..).unwrap_or_default().split('\n');
    let mut found = lines.next().unwrap_or_default().to_owned();
    for next in lines {
        found.push('\n');
        found.push_str(dedented(next, column));
    }
    found.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{Column, Marker, Place};
    use crate::{Block, blocks};

    fn listed(outer: &[Column], column: Column, marker: Option<Marker>, block: Block) -> Block {
        Block::Listed(Place { outer: outer.to_vec(), column, marker }, Box::new(block))
    }

    fn text(value: &str) -> Block {
        Block::Text(value.to_owned())
    }

    #[test]
    fn items_nest_and_keep_what_belongs_to_them() {
        let source =
            "前言\n\n- 一\n  接著同一項\n\n  第二段\n\n  > 引用\n  - 子項\n    ```sh\n    ls\n    ```\n- 二\n\n後記";
        let outer = [Column::Bullet];
        let bullet = Some(Marker::Bullet);
        assert_eq!(
            blocks(source),
            [
                text("前言"),
                listed(&[], Column::Bullet, bullet, text("一\n接著同一項")),
                listed(&[], Column::Bullet, None, text("第二段")),
                listed(&[], Column::Bullet, None, Block::Quote("引用".to_owned())),
                listed(&outer, Column::Bullet, bullet, text("子項")),
                listed(&outer, Column::Bullet, None, Block::Code("sh".to_owned(), "ls".to_owned())),
                listed(&[], Column::Bullet, bullet, text("二")),
                text("後記"),
            ]
        );
    }

    #[test]
    fn numbers_share_the_widest_column_and_tick_boxes_are_recognised() {
        let number = |number, value: &str| listed(&[], Column::Number(2), Some(Marker::Number(number)), text(value));
        assert_eq!(blocks("9. 九\n10. 十"), [number(9, "九"), number(10, "十")]);
        let task = |done, value: &str| listed(&[], Column::Task, Some(Marker::Task(done)), text(value));
        assert_eq!(blocks("- [ ] 做\n- [x] 好了"), [task(false, "做"), task(true, "好了")]);
        assert_eq!(blocks("- ☑ 好了"), [task(true, "好了")]);
        // 空的項目、一開頭就是子清單的項目，符號都還在
        let bullet = Some(Marker::Bullet);
        assert_eq!(
            blocks("- - 內"),
            [
                listed(&[], Column::Bullet, bullet, text("")),
                listed(&[Column::Bullet], Column::Bullet, bullet, text("內")),
            ]
        );
    }

    #[test]
    fn very_deep_lists_stay_as_written() {
        let source = format!("{}x", "- ".repeat(200));
        assert!(blocks(&source).len() <= super::DEEPEST + 1);
    }

    #[test]
    fn a_very_long_list_stays_in_one_piece() {
        let listed = |count: usize| blocks(&"- 一項\n".repeat(count));
        assert_eq!(listed(super::MOST).len(), super::MOST);
        let long = listed(super::MOST + 1);
        assert!(matches!(long.as_slice(), [Block::Text(_)]), "{}", long.len());
    }
}
