//! 整份 markdown 檔：README 常見的東西先換成區塊排得出來的寫法（HTML 標籤、圖片、勾選框、開頭的 front matter），再切成區塊。

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::{Block, blocks};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Block(Block),
    /// 自己一段的圖：替代文字與檔案（相對這份 markdown）
    Picture(String, String),
}

/// 網路上的圖不抓，只留連結
fn remote(source: &str) -> bool {
    source.contains("://") || source.starts_with("//") || source.starts_with("data:")
}

/// HTML 標籤換成 markdown；一段一段給時，還沒收尾的連結與標題接著算
#[derive(Default)]
struct Tags {
    /// 開著的 `<a>` 指到哪裡
    links: Vec<Option<String>>,
    /// 在 `<h1>`～`<h6>` 裡：markdown 的標題只有一行
    heading: bool,
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.match_indices(name).map(|(at, _)| at).find(|at| {
        let before = lower.get(..*at).and_then(|text| text.chars().next_back());
        before.is_some_and(char::is_whitespace)
            && lower.get(at.saturating_add(name.len())..).is_some_and(|rest| rest.trim_start().starts_with('='))
    })?;
    let value = tag.get(at..)?.split_once('=')?.1.trim_start();
    let quote = value.chars().next().filter(|first| ['"', '\''].contains(first));
    let text = match quote {
        Some(quote) => value.get(1..)?.split(quote).next()?,
        None => value.split([' ', '>', '\n']).next()?,
    };
    Some(text.to_owned())
}

/// 標籤在 `source` 開頭：到哪裡結束（引號裡的 `>` 不算）
fn end_of_tag(source: &str) -> Option<usize> {
    if source.starts_with("<!--") {
        return source.find("-->").map(|at| at.saturating_add(3));
    }
    let mut quote = None;
    for (at, letter) in source.char_indices() {
        match quote {
            Some(open) if open == letter => quote = None,
            None if ['"', '\''].contains(&letter) => quote = Some(letter),
            None if letter == '>' => return Some(at.saturating_add(1)),
            _ => {}
        }
    }
    None
}

impl Tags {
    fn tag(&mut self, tag: &str) -> String {
        let inner = tag.trim_start_matches('<').trim_end_matches('>').trim_end_matches('/');
        let closing = inner.starts_with('/');
        let name = inner.trim_start_matches('/').split(|one: char| !one.is_ascii_alphanumeric()).next();
        let name = name.unwrap_or_default().to_ascii_lowercase();
        let paragraph = || if self.heading { " " } else { "\n\n" }.to_owned();
        match name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.heading = !closing;
                let level = name.trim_start_matches('h').parse().unwrap_or(1);
                if closing { "\n\n".to_owned() } else { format!("\n\n{} ", "#".repeat(level)) }
            }
            "p" | "div" | "table" | "tr" | "ul" | "ol" | "details" | "section" | "center" | "blockquote" | "pre" => {
                paragraph()
            }
            "summary" => if closing { "**\n\n" } else { "\n\n**" }.to_owned(),
            "li" if !closing => "\n- ".to_owned(),
            "td" | "th" => " ".to_owned(),
            "br" => if self.heading { " " } else { "  \n" }.to_owned(),
            "hr" => "\n\n---\n\n".to_owned(),
            "img" => attribute(tag, "src").map_or_default(|source| {
                let alt = attribute(tag, "alt").unwrap_or_default().replace(['[', ']'], "");
                format!("![{alt}](<{source}>)")
            }),
            "a" if !closing => {
                let link = attribute(tag, "href");
                let shown = if link.is_some() { "[" } else { "" };
                self.links.push(link);
                shown.to_owned()
            }
            "a" => self.links.pop().flatten().map_or_default(|link| format!("](<{link}>)")),
            "b" | "strong" => "**".to_owned(),
            "i" | "em" => "*".to_owned(),
            "code" | "kbd" => "`".to_owned(),
            _ => String::new(),
        }
    }

    /// 一整塊 HTML：標籤換掉，文字不縮排（縮排四格會變成程式碼），裡面的符號照字面
    fn block(&mut self, source: &str) -> String {
        let mut converted = String::from("\n\n");
        let mut rest = source;
        while !rest.is_empty() {
            if let Some(end) = rest.starts_with('<').then(|| end_of_tag(rest)).flatten() {
                converted.push_str(&self.tag(rest.get(..end).unwrap_or_default()));
                rest = rest.get(end..).unwrap_or_default();
                continue;
            }
            let end = rest.char_indices().skip(1).find(|(_, letter)| *letter == '<').map_or(rest.len(), |(at, _)| at);
            for (index, line) in rest.get(..end).unwrap_or_default().split('\n').enumerate() {
                if index > 0 && !converted.ends_with('\n') {
                    converted.push(if self.heading { ' ' } else { '\n' });
                }
                let line = if index > 0 { line.trim_start() } else { line };
                for letter in line.chars() {
                    if ['*', '_', '`', '[', ']'].contains(&letter) {
                        converted.push('\\');
                    }
                    converted.push(letter);
                }
            }
            rest = rest.get(end..).unwrap_or_default();
        }
        converted.push_str("\n\n");
        converted
    }
}

pub const fn options() -> Options {
    Options::ENABLE_TABLES.union(Options::ENABLE_STRIKETHROUGH).union(Options::ENABLE_TASKLISTS)
}

/// 把每一段換掉；範圍依序、不重疊
fn replaced(source: &str, changes: Vec<(Range<usize>, String)>) -> String {
    let mut result = String::with_capacity(source.len());
    let mut copied = 0;
    for (range, text) in changes {
        result.push_str(source.get(copied..range.start).unwrap_or_default());
        result.push_str(&text);
        copied = range.end;
    }
    result.push_str(source.get(copied..).unwrap_or_default());
    result
}

/// HTML 換成 markdown，勾選框換成看得懂的符號
fn plain(source: &str) -> String {
    let mut tags = Tags::default();
    let mut changes = Vec::new();
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        let text = source.get(range.clone()).unwrap_or_default();
        match event {
            Event::Start(Tag::HtmlBlock) => changes.push((range, tags.block(text))),
            Event::InlineHtml(_) => changes.push((range, tags.tag(text))),
            Event::TaskListMarker(done) => changes.push((range, if done { "☑" } else { "☐" }.to_owned())),
            Event::Start(_)
            | Event::End(_)
            | Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::FootnoteReference(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Rule => {}
        }
    }
    replaced(source, changes)
}

/// 檔案開頭的欄位
pub struct FrontMatter<'a> {
    pub language: &'static str,
    pub fields: &'a str,
    /// 後面的內文
    pub body: &'a str,
}

/// 開頭的 `---` 到 `---`（YAML）或 `+++` 到 `+++`（TOML）
pub fn front_matter(source: &str) -> Option<FrontMatter<'_>> {
    let (first, rest) = source.split_once('\n')?;
    let first = first.strip_suffix('\r').unwrap_or(first);
    let language = match first {
        "---" => "yaml",
        "+++" => "toml",
        _ => return None,
    };
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        let end = at + line.len();
        if line.trim_end() == first {
            return Some(FrontMatter { language, fields: rest.get(..at)?, body: rest.get(end..)? });
        }
        at = end;
    }
    None
}

/// 只有圖（可以包在連結裡）的一段，而且都是本機的檔案
fn pictures(text: &str) -> Option<Vec<Part>> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    for event in Parser::new_ext(text, options()) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                inside = true;
                found.push((String::new(), dest_url.into_string()));
            }
            Event::End(TagEnd::Image) => inside = false,
            Event::Text(alt) if inside => {
                if let Some((label, _)) = found.last_mut() {
                    label.push_str(&alt);
                }
            }
            Event::Text(other) if other.trim().is_empty() => {}
            Event::Start(Tag::Paragraph | Tag::Link { .. })
            | Event::End(TagEnd::Paragraph | TagEnd::Link)
            | Event::SoftBreak
            | Event::HardBreak => {}
            Event::Start(_)
            | Event::End(_)
            | Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::FootnoteReference(_)
            | Event::InlineHtml(_)
            | Event::Rule
            | Event::TaskListMarker(_) => return None,
        }
    }
    let local = !found.is_empty() && found.iter().all(|(_, source)| !remote(source));
    local.then(|| found.into_iter().map(|(alt, source)| Part::Picture(alt, source)).collect())
}

/// 夾在字裡的圖變成連結；已經在連結裡的只留替代文字
fn linked(text: &str) -> String {
    let mut changes = Vec::new();
    let mut nested = false;
    let mut image: Option<(Range<usize>, String, String)> = None;
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { .. }) => nested = true,
            Event::End(TagEnd::Link) => nested = false,
            Event::Start(Tag::Image { dest_url, .. }) => {
                image = Some((range, dest_url.into_string(), String::new()));
            }
            Event::Text(alt) => {
                if let Some((_, _, label)) = &mut image {
                    label.push_str(&alt);
                }
            }
            Event::End(TagEnd::Image) => {
                if let Some((whole, source, alt)) = image.take() {
                    let name = source.rsplit('/').next().unwrap_or_default();
                    let label = crate::escape(if alt.is_empty() { name } else { &alt });
                    changes.push((whole, if nested { label } else { format!("[{label}](<{source}>)") }));
                }
            }
            Event::Start(_)
            | Event::End(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::FootnoteReference(_)
            | Event::InlineHtml(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::TaskListMarker(_) => {}
        }
    }
    replaced(text, changes)
}

/// 夾在字裡的圖換成連結
fn finished(block: Block) -> Block {
    match block {
        Block::Text(text) => Block::Text(linked(&text)),
        Block::Quote(text) => Block::Quote(linked(&text)),
        Block::Table(rows) => {
            Block::Table(rows.into_iter().map(|row| row.iter().map(|cell| linked(cell)).collect()).collect())
        }
        Block::Heading(level, text) => Block::Heading(level, text.trim().to_owned()),
        Block::Listed(place, inner) => Block::Listed(place, Box::new(finished(*inner))),
        other @ (Block::Code(..) | Block::Rule) => other,
    }
}

#[must_use]
pub fn document(source: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let source = source.trim_start_matches('\u{feff}');
    let front = front_matter(source).unwrap_or(FrontMatter { language: "", fields: "", body: source });
    if !front.fields.trim().is_empty() {
        parts.push(Part::Block(Block::Code(front.language.to_owned(), front.fields.trim_end().to_owned())));
    }
    for block in blocks(&plain(front.body)) {
        // 清單外自己一段的圖才單獨排
        let found = if let Block::Text(text) = &block { pictures(text) } else { None };
        match found {
            Some(found) => parts.extend(found),
            None => parts.push(Part::Block(finished(block))),
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::{Part, document};
    use crate::{Block, Column, Marker, Place};

    fn text(source: &str) -> Part {
        Part::Block(Block::Text(source.to_owned()))
    }

    fn heading(level: u8, source: &str) -> Part {
        Part::Block(Block::Heading(level, source.to_owned()))
    }

    #[test]
    fn html_in_a_readme_becomes_markdown() {
        let source = "<h1 align=\"center\">\n  <img src=\"icon.svg\" alt=\"\" /> My App\n</h1>\n\n\
            <p align=\"center\">\n    First line;<br />\n    snake_case <b>bold</b>\n</p>\n\n\
            <!-- hidden\n\nstill hidden -->\n<td width=\"50%\" title=\"a > b\">\n\n### Inside\n\nPress <kbd>K</kbd>\n\n</td>\n";
        let found = document(source);
        assert_eq!(found[0], heading(1, "My App"), "{found:?}");
        assert_eq!(found[1], text("First line;  \nsnake\\_case **bold**"));
        assert_eq!(found[2..], [heading(3, "Inside"), text("Press `K`")]);
    }

    #[test]
    fn local_pictures_stand_alone_and_remote_ones_stay_links() {
        let source = "![one](a.png)\n\nsee ![two](b/c.png) here\n\n[![ci](https://x/y.svg)](https://ci)\n\n\
            <p>\n<a href=\"#x\"><picture>\n<source srcset=\"d.png\" />\n<img src=\"l.png\" alt=\"hero\" /></picture></a>\n</p>\n";
        assert_eq!(
            document(source),
            [
                Part::Picture("one".to_owned(), "a.png".to_owned()),
                text("see [two](<b/c.png>) here"),
                text("[ci](https://ci)"),
                Part::Picture("hero".to_owned(), "l.png".to_owned()),
            ]
        );
    }

    #[test]
    fn front_matter_and_tick_boxes_are_readable() {
        let found = document("---\nname: x\n---\n# T\n\n- [ ] a\n- [x] b\n");
        assert_eq!(found[0], Part::Block(Block::Code("yaml".to_owned(), "name: x".to_owned())));
        let task = |done, value: &str| {
            let place = Place { outer: Vec::new(), column: Column::Task, marker: Some(Marker::Task(done)) };
            Part::Block(Block::Listed(place, Box::new(Block::Text(value.to_owned()))))
        };
        assert_eq!(found[1..], [heading(1, "T"), task(false, "a"), task(true, "b")]);
        let toml = document("+++\na = 1\n+++\nx\n");
        assert_eq!(toml, [Part::Block(Block::Code("toml".to_owned(), "a = 1".to_owned())), text("x")]);
        // 只是一條分隔線
        assert_eq!(document("---\nplain\n"), [Part::Block(Block::Rule), text("plain")]);
    }
}
