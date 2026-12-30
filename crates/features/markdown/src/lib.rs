//! 把 markdown 切成一塊一塊，畫面各用各的樣子排。行內樣式（粗體、連結、清單符號）留在原文裡給畫面解析；
//! 畫面解析不了的東西（標題、程式碼、表格、引用、分隔線）在這裡分出來。

pub mod diagram;
mod document;
mod embedded;
mod inline;
mod list;

use std::mem;
use std::ops::Range;

pub use document::{Part, document};
pub use embedded::embedded;
pub use inline::{FILE_LINK, decorate, escape, location};
pub use list::{Column, Marker, Place};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// 段落（或太深的清單）的 markdown 原文
    Text(String),
    /// 清單裡的一塊
    Listed(Place, Box<Self>),
    /// 第幾級與去掉標記的文字
    Heading(u8, String),
    /// 程式碼區塊標的語言（沒標是空的）與內容
    Code(String, String),
    /// 表格各列的儲存格（markdown 原文）；第一列是標頭
    Table(Vec<Vec<String>>),
    /// 引用裡的 markdown 原文（去掉 `>`）
    Quote(String),
    Rule,
}

/// 正在收集內容的區塊
enum Open {
    Heading(u8, String),
    Code(String, String),
    Table(Vec<Vec<String>>),
}

#[derive(Default)]
struct Splitter {
    blocks: Vec<Block>,
    /// 還沒收成區塊的原文從哪裡開始
    pending: usize,
    open: Option<Open>,
    /// 正在收的清單與它結束的位置
    list: Option<(list::Listing, usize)>,
    /// 這份原文是第幾層清單的內容
    level: usize,
    /// 在引用或表格裡面：整塊已經收走，裡面的事件不看
    inside: usize,
    /// 段落與太深的清單的層數；回到 0 就是一塊結束
    depth: usize,
}

impl Splitter {
    /// 把 `pending` 到 `end` 的原文收成一塊段落
    fn flush(&mut self, source: &str, end: usize) {
        let text = source.get(self.pending..end).unwrap_or_default();
        // 只去掉前面的空行：留著第一行的縮排，清單的層級才不會跑掉
        let text = text.trim_start_matches(['\n', '\r']).trim_end();
        if !text.is_empty() {
            self.blocks.push(Block::Text(text.to_owned()));
        }
        self.pending = self.pending.max(end);
    }

    /// 開始收一塊要讀裡面事件的區塊
    fn begin(&mut self, source: &str, range: &Range<usize>, open: Open) {
        self.flush(source, range.start);
        self.pending = range.end;
        self.open = Some(open);
    }

    fn special(&mut self, source: &str, range: &Range<usize>, block: Block) {
        self.flush(source, range.start);
        self.blocks.push(block);
        self.pending = range.end;
    }

    /// 表格裡面的事件：收各列的儲存格
    fn cell(&mut self, source: &str, event: &Event<'_>, range: Range<usize>) {
        let Some(Open::Table(rows)) = &mut self.open else {
            return;
        };
        if matches!(event, Event::Start(Tag::TableHead | Tag::TableRow)) {
            rows.push(Vec::new());
        } else if matches!(event, Event::Start(Tag::TableCell))
            && let Some(row) = rows.last_mut()
        {
            row.push(source.get(range).unwrap_or_default().trim().trim_matches('|').trim().to_owned());
        } else if matches!(event, Event::End(TagEnd::Table)) {
            let finished = mem::take(rows);
            self.open = None;
            self.blocks.push(Block::Table(finished));
        }
    }

    /// 清單開始或正在收時的事件，收完就換成各塊；不是清單的事回傳 `false`
    fn listing(&mut self, source: &str, event: &Event<'_>, range: &Range<usize>) -> bool {
        if let Some((open, end)) = &mut self.list {
            let end = *end;
            if open.take(event, range.clone())
                && let Some((finished, _)) = self.list.take()
            {
                self.blocks.extend(finished.blocks(source, self.level));
                self.pending = end;
            }
            return true;
        }
        match event {
            Event::Start(Tag::List(start)) if self.depth == 0 && self.level < list::DEEPEST => {
                self.flush(source, range.start);
                self.list = Some((list::Listing::new(*start), range.end));
                true
            }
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
            | Event::TaskListMarker(_) => false,
        }
    }

    fn take(&mut self, source: &str, event: Event<'_>, range: Range<usize>) {
        if self.inside > 0 {
            if matches!(event, Event::Start(Tag::BlockQuote(_) | Tag::Table(_))) {
                self.inside = self.inside.saturating_add(1);
            } else if matches!(event, Event::End(TagEnd::BlockQuote(_) | TagEnd::Table)) {
                self.inside = self.inside.saturating_sub(1);
            }
            return;
        }
        if matches!(self.open, Some(Open::Table(_))) {
            return self.cell(source, &event, range);
        }
        if self.listing(source, &event, &range) {
            return;
        }
        match event {
            Event::Start(Tag::BlockQuote(_)) => {
                let quoted = unquoted(source.get(range.clone()).unwrap_or_default());
                self.special(source, &range, Block::Quote(quoted));
                self.inside = 1;
            }
            Event::Start(Tag::Table(_)) => self.begin(source, &range, Open::Table(Vec::new())),
            Event::Start(Tag::Heading { level, .. }) => {
                self.begin(source, &range, Open::Heading(depth_of(level), String::new()));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                self.begin(source, &range, Open::Code(language(&kind), String::new()));
            }
            Event::End(TagEnd::Heading(_) | TagEnd::CodeBlock) => match self.open.take() {
                Some(Open::Heading(level, text)) => self.blocks.push(Block::Heading(level, text)),
                Some(Open::Code(language, text)) => {
                    self.blocks.push(Block::Code(language, text.trim_end_matches('\n').to_owned()));
                }
                Some(Open::Table(_)) | None => {}
            },
            Event::Text(text) | Event::Code(text) => {
                if let Some(Open::Heading(_, collected) | Open::Code(_, collected)) = &mut self.open {
                    collected.push_str(&text);
                }
            }
            Event::Rule => self.special(source, &range, Block::Rule),
            Event::Start(Tag::Paragraph | Tag::List(_)) => self.depth = self.depth.saturating_add(1),
            Event::End(TagEnd::Paragraph | TagEnd::List(_)) => {
                self.depth = self.depth.saturating_sub(1);
                if self.depth == 0 {
                    self.flush(source, range.end);
                }
            }
            // 行內的東西留在原文裡
            Event::Start(_)
            | Event::End(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::TaskListMarker(_) => {}
        }
    }
}

/// 畫面只分三種大小
const fn depth_of(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 | HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => 3,
    }
}

/// ```` ```rust,ignore ```` 的 `rust`
fn language(kind: &CodeBlockKind<'_>) -> String {
    let CodeBlockKind::Fenced(info) = kind else {
        return String::new();
    };
    info.split([' ', ',', '{']).next().unwrap_or_default().to_owned()
}

fn unquoted(source: &str) -> String {
    let lines = source.lines().map(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix('>').unwrap_or(line);
        line.strip_prefix(' ').unwrap_or(line)
    });
    lines.collect::<Vec<_>>().join("\n").trim_end().to_owned()
}

#[must_use]
pub fn blocks(source: &str) -> Vec<Block> {
    let found = blocks_at(source, 0);
    if found.iter().filter(|block| matches!(block, Block::Listed(..))).count() > list::MOST {
        return blocks_at(source, list::DEEPEST);
    }
    found
}

fn blocks_at(source: &str, level: usize) -> Vec<Block> {
    let mut splitter = Splitter { level, ..Splitter::default() };
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        splitter.take(source, event, range);
    }
    splitter.flush(source, source.len());
    splitter.blocks
}

#[cfg(test)]
mod tests {
    use super::{Block, blocks};

    fn text(value: &str) -> Block {
        Block::Text(value.to_owned())
    }

    fn code(value: &str) -> Block {
        Block::Code(String::new(), value.to_owned())
    }

    #[test]
    fn splits_the_parts_the_screen_cannot_parse_itself() {
        let source = "# 標題 `x`\n\n第一段**粗**\n第二行\n\n```rust\nfn main() {}\n    // 縮排\n```\n\n---\n> 引用\n> 兩行\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let expected = [
            Block::Heading(1, "標題 x".to_owned()),
            text("第一段**粗**\n第二行"),
            Block::Code("rust".to_owned(), "fn main() {}\n    // 縮排".to_owned()),
            Block::Rule,
            Block::Quote("引用\n兩行".to_owned()),
            Block::Table(vec![vec!["a".to_owned(), "b".to_owned()], vec!["1".to_owned(), "2".to_owned()]]),
        ];
        assert_eq!(blocks(source), expected);
    }

    #[test]
    fn code_inside_a_list_splits_the_list() {
        let source = "1. 一\n\n   ```\n   ls\n   ```\n2. 二\n   - 子項\n";
        let found = blocks(source);
        let kinds: Vec<(&Block, bool)> = found
            .iter()
            .map(|block| match block {
                Block::Listed(place, inner) => (inner.as_ref(), place.marker.is_some()),
                other @ (Block::Text(_)
                | Block::Heading(..)
                | Block::Code(..)
                | Block::Table(_)
                | Block::Quote(_)
                | Block::Rule) => (other, false),
            })
            .collect();
        assert_eq!(kinds, [(&text("一"), true), (&code("ls"), false), (&text("二"), true), (&text("子項"), true)]);
    }

    #[test]
    fn broken_input_keeps_all_the_text() {
        assert_eq!(blocks(""), []);
        assert_eq!(blocks("```\n沒有收尾"), [code("沒有收尾")]);
        assert_eq!(blocks("Vec<String> 與 <b>"), [text("Vec<String> 與 <b>")]);
        assert_eq!(blocks("<div>\nx\n</div>"), [text("<div>\nx\n</div>")]);
    }
}

#[cfg(test)]
mod behaviour {
    use super::{Block, blocks, decorate};

    #[test]
    fn tables_and_strikethrough_are_understood() {
        assert!(blocks("|a|b|\n|-|-|\n|1|2|").iter().any(|block| matches!(block, Block::Table(_))));
        let text = blocks("~~gone~~");
        assert!(matches!(text.as_slice(), [Block::Text(_)]));
    }

    #[test]
    fn only_path_like_words_ask_for_a_file_link() {
        let mut asked = Vec::new();
        drop(decorate("see src/a.rs and http://x.com/a and plain", "#fff", |word| {
            asked.push(word.to_owned());
            None
        }));
        assert_eq!(asked, ["src/a.rs"]);
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::{blocks, decorate, escape, location};

    proptest! {
        // agent 的回覆與使用者的訊息是任意文字：怎麼切、怎麼改寫都不能 panic
        #[test]
        fn arbitrary_text_never_breaks_the_parsers(source in "(?s).{0,400}") {
            drop(blocks(&source));
            drop(decorate(&source, "#ffffff", |_| Some(0)));
            drop(decorate(&source, "#ffffff", |_| None));
        }

        #[test]
        fn every_punctuation_mark_is_escaped(source in "(?s).{0,200}") {
            let escaped = escape(&source);
            let mut letters = escaped.chars();
            while let Some(letter) = letters.next() {
                if letter == '\\' {
                    prop_assert!(letters.next().is_some_and(|next| next.is_ascii_punctuation()));
                } else {
                    prop_assert!(!letter.is_ascii_punctuation(), "{escaped}");
                }
            }
        }

        #[test]
        fn a_location_is_a_prefix_of_what_was_given(text in "(?s).{0,80}") {
            let (path, _) = location(&text);
            prop_assert!(text.starts_with(path));
        }
    }
}
