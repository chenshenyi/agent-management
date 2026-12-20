//! 把 markdown 切成一塊一塊，畫面各用各的樣子排。行內樣式（粗體、連結、清單符號）留在原文裡給畫面解析；
//! 畫面解析不了的東西（標題、程式碼、表格、引用、分隔線）在這裡分出來。

use std::ops::Range;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// 段落或清單的 markdown 原文
    Text(String),
    /// 第幾級與去掉標記的文字
    Heading(u8, String),
    /// 程式碼區塊的內容或表格的原文：照原樣用等寬字顯示
    Code(String),
    /// 引用裡的 markdown 原文（去掉 `>`）
    Quote(String),
    Rule,
}

/// 正在收集內容的區塊
enum Open {
    Heading(u8, String),
    Code(String),
}

#[derive(Default)]
struct Splitter {
    blocks: Vec<Block>,
    /// 還沒收成區塊的原文從哪裡開始
    pending: usize,
    open: Option<Open>,
    /// 在引用或表格裡面：整塊已經收走，裡面的事件不看
    inside: usize,
    /// 清單與段落的層數；回到 0 就是一塊結束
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

    fn special(&mut self, source: &str, range: &Range<usize>, block: Block) {
        self.flush(source, range.start);
        self.blocks.push(block);
        self.pending = range.end;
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
        match event {
            Event::Start(Tag::BlockQuote(_)) => {
                let quoted = unquoted(source.get(range.clone()).unwrap_or_default());
                self.special(source, &range, Block::Quote(quoted));
                self.inside = 1;
            }
            Event::Start(Tag::Table(_)) => {
                let table = source.get(range.clone()).unwrap_or_default().trim_end().to_owned();
                self.special(source, &range, Block::Code(table));
                self.inside = 1;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                self.flush(source, range.start);
                self.pending = range.end;
                self.open = Some(Open::Heading(depth_of(level), String::new()));
            }
            Event::Start(Tag::CodeBlock(_)) => {
                self.flush(source, range.start);
                self.pending = range.end;
                self.open = Some(Open::Code(String::new()));
            }
            Event::End(TagEnd::Heading(_) | TagEnd::CodeBlock) => match self.open.take() {
                Some(Open::Heading(level, text)) => self.blocks.push(Block::Heading(level, text)),
                Some(Open::Code(text)) => self.blocks.push(Block::Code(text.trim_end_matches('\n').to_owned())),
                None => {}
            },
            Event::Text(text) | Event::Code(text) => {
                if let Some(Open::Heading(_, collected) | Open::Code(collected)) = &mut self.open {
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
    let mut splitter = Splitter::default();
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
        Block::Code(value.to_owned())
    }

    #[test]
    fn splits_the_parts_the_screen_cannot_parse_itself() {
        let source = "# 標題 `x`\n\n第一段**粗**\n第二行\n\n```rust\nfn main() {}\n    // 縮排\n```\n\n---\n> 引用\n> 兩行\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let expected = [
            Block::Heading(1, "標題 x".to_owned()),
            text("第一段**粗**\n第二行"),
            code("fn main() {}\n    // 縮排"),
            Block::Rule,
            Block::Quote("引用\n兩行".to_owned()),
            code("| a | b |\n|---|---|\n| 1 | 2 |"),
        ];
        assert_eq!(blocks(source), expected);
    }

    #[test]
    fn code_inside_a_list_splits_the_list() {
        let source = "1. 一\n\n   ```\n   ls\n   ```\n2. 二\n   - 子項\n";
        assert_eq!(blocks(source), [text("1. 一"), code("ls"), text("2. 二\n   - 子項")]);
    }

    #[test]
    fn broken_input_keeps_all_the_text() {
        assert_eq!(blocks(""), []);
        assert_eq!(blocks("```\n沒有收尾"), [code("沒有收尾")]);
        assert_eq!(blocks("Vec<String> 與 <b>"), [text("Vec<String> 與 <b>")]);
        assert_eq!(blocks("<div>\nx\n</div>"), [text("<div>\nx\n</div>")]);
    }
}
