//! 語法上色接到畫面：挑啟用中的語言、把 diff 的行分段上色、片段變成 `StyledText`。

use std::cell::RefCell;
use std::fs;
use std::iter;
use std::sync::Arc;
use std::time::SystemTime;

use am_diff::{Kind as LineKind, Line};
use am_highlight::{BUILT_IN, Definition, Kind};
use slint::{Color, ComponentHandle as _, StyledText};

use crate::actions::Context;
use crate::actions::plugins;
use crate::gui::ui::{AppWindow, Theme};
use crate::model::plugins as plugins_model;

/// 一行的片段；空的是不上色
pub type Spans = Vec<(String, Kind)>;

/// 上色用的顏色（取自 `Theme`，深色與淺色不同）
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Palette {
    keyword: String,
    text: String,
    comment: String,
    number: String,
    kind: String,
    function: String,
    /// 回覆裡行內程式碼的顏色
    pub inline_code: String,
}

fn hex(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.red(), color.green(), color.blue())
}

impl Palette {
    pub fn read(window: &AppWindow) -> Self {
        let theme = window.global::<Theme<'_>>();
        Self {
            keyword: hex(theme.get_syntax_keyword()),
            text: hex(theme.get_syntax_text()),
            comment: hex(theme.get_syntax_comment()),
            number: hex(theme.get_syntax_number()),
            kind: hex(theme.get_syntax_type()),
            function: hex(theme.get_syntax_function()),
            inline_code: hex(theme.get_inline_code()),
        }
    }

    fn of(&self, kind: Kind) -> Option<&str> {
        match kind {
            Kind::Plain => None,
            Kind::Keyword => Some(&self.keyword),
            Kind::Text => Some(&self.text),
            Kind::Comment => Some(&self.comment),
            Kind::Number => Some(&self.number),
            Kind::Type => Some(&self.kind),
            Kind::Function => Some(&self.function),
        }
    }
}

/// 啟用中的語言，與畫面現在用的顏色
#[derive(Debug, Default)]
pub struct Languages {
    definitions: Vec<Definition>,
    pub palette: Palette,
}

/// 讀一次留著；安裝、解除安裝或停用清單變了才重讀（跟 `addons` 一樣只看記號的修改時間）
#[derive(Debug, Default)]
pub struct Cache(RefCell<Option<(Stamp, Arc<Languages>)>>);

type Stamp = (Option<SystemTime>, Vec<String>, Palette);

impl Cache {
    /// 顏色也算在依據裡：換了深淺色就重做
    pub fn current(&self, context: &Context, window: &AppWindow) -> Arc<Languages> {
        let changed = fs::metadata(plugins::changed_marker(context)).and_then(|one| one.modified()).ok();
        let palette = Palette::read(window);
        let stamp = (changed, context.config.plugins.disabled.clone(), palette.clone());
        let mut held = self.0.borrow_mut();
        if let Some((seen, languages)) = held.as_ref()
            && *seen == stamp
        {
            return Arc::clone(languages);
        }
        let languages = Arc::new(Languages::enabled(context, palette));
        *held = Some((stamp, Arc::clone(&languages)));
        languages
    }
}

impl Languages {
    /// 市集裝的排在前面（同一個副檔名以它為準）
    fn enabled(context: &Context, palette: Palette) -> Self {
        let config = &context.config;
        let installed = plugins::languages(context);
        let built_in = BUILT_IN.iter().filter(|(id, _)| plugins_model::enabled(config, id)).map(|&(_, text)| text);
        let installed = installed.iter().map(String::as_str).filter(|_| config.enabled("highlight"));
        let definitions = installed.chain(built_in).filter_map(|text| Definition::parse(text).ok()).collect();
        Self { definitions, palette }
    }

    /// `name` 是副檔名或語言名稱；沒有對應的語言就回傳 `None`
    pub fn color(&self, name: &str, lines: &[&str]) -> Option<Vec<Spans>> {
        let (definition, extension) =
            self.definitions.iter().find_map(|one| one.extension_for(name).map(|extension| (one, extension)))?;
        Some(definition.highlight(extension, lines))
    }

    /// 檔案路徑的語言：副檔名，沒有的用檔名（`Makefile`）
    fn name(path: &str) -> &str {
        let file = path.rsplit('/').next().unwrap_or(path);
        file.rsplit_once('.').map_or(file, |(_, extension)| extension)
    }

    fn fill(&self, lines: &[Line], rows: &[usize], path: &str, found: &mut [Spans]) {
        let texts: Vec<String> =
            rows.iter().filter_map(|&row| lines.get(row)).map(|line| line.text.replace('\t', "    ")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let by_name = self.color(Self::name(path), &texts);
        // 沒有副檔名的腳本看第一行的 `#!`
        let colored = by_name.or_else(|| shebang(texts.first()?).and_then(|name| self.color(&name, &texts)));
        let Some(colored) = colored else {
            return;
        };
        for (&row, spans) in rows.iter().zip(colored) {
            if let Some(slot) = found.get_mut(row) {
                *slot = spans;
            }
        }
    }

    /// 檔案內容或 diff 的每一行。`path` 是單一檔案的路徑；commit 用各檔案的標頭。
    /// 刪掉的行與其他行分開上色，沒收尾的字串才不會互相影響
    pub fn lines(&self, lines: &[Line], path: &str) -> Vec<Spans> {
        let mut found = vec![Spans::new(); lines.len()];
        let mut path = path.to_owned();
        let (mut kept, mut removed) = (Vec::new(), Vec::new());
        for (row, line) in lines.iter().enumerate() {
            match line.kind {
                LineKind::Context | LineKind::Added => kept.push(row),
                LineKind::Removed => removed.push(row),
                LineKind::Note | LineKind::File => {
                    for rows in [&mut kept, &mut removed] {
                        self.fill(lines, rows, &path, &mut found);
                        rows.clear();
                    }
                    if line.kind == LineKind::File {
                        path.clone_from(&line.text);
                    }
                }
            }
        }
        for rows in [kept, removed] {
            self.fill(lines, &rows, &path, &mut found);
        }
        found
    }
}

/// 折行後的每一列分到原本那一行的哪些片段。`widths` 是每一列的字數，`lines` 是折行前各行的片段與字數
pub fn split(lines: &[(&[(String, Kind)], usize)], widths: &[usize]) -> Vec<Spans> {
    let mut lines = lines.iter();
    let mut current = lines.next();
    let mut left = current.map_or(0, |&(_, total)| total);
    let mut spans = current.map(|&(spans, _)| spans.iter());
    let mut partial: Option<(String, Kind)> = None;
    widths
        .iter()
        .map(|&width| {
            let mut row = Spans::new();
            let mut wanted = width;
            while wanted > 0 {
                let Some((text, kind)) = partial.take().or_else(|| spans.as_mut().and_then(Iterator::next).cloned())
                else {
                    break;
                };
                let cut = text.char_indices().nth(wanted).map_or(text.len(), |(index, _)| index);
                let (now, later) = text.split_at(cut);
                wanted = wanted.saturating_sub(now.chars().count());
                row.push((now.to_owned(), kind));
                if !later.is_empty() {
                    partial = Some((later.to_owned(), kind));
                }
            }
            left = left.saturating_sub(width);
            if left == 0 {
                current = lines.next();
                left = current.map_or(0, |&(_, total)| total);
                spans = current.map(|&(next, _)| next.iter());
                partial = None;
            }
            row
        })
        .collect()
}

/// `#!/usr/bin/env python3` 這類第一行指的語言名稱（`python`）
fn shebang(first: &str) -> Option<String> {
    let mut words = first.strip_prefix("#!")?.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    let name = if program == "env" { words.next()? } else { program };
    Some(name.trim_end_matches(|letter: char| letter.is_ascii_digit() || letter == '.').to_owned())
}

/// 有沒有任何要上色的片段
pub fn colored(spans: &[(String, Kind)]) -> bool {
    spans.iter().any(|(_, kind)| *kind != Kind::Plain)
}

/// 一行的 markdown。開頭的零寬空白讓縮排與行首符號照字面顯示
pub fn markup(spans: &[(String, Kind)], palette: &Palette) -> String {
    let parts = spans.iter().map(|(text, kind)| {
        let text = am_markdown::escape(text);
        palette.of(*kind).map_or_else(|| text.clone(), |color| format!("<font color=\"{color}\">{text}</font>"))
    });
    iter::once("\u{200b}".to_owned()).chain(parts).collect()
}

pub fn styled(markdown: &str, plain: &str) -> StyledText {
    StyledText::from_markdown(markdown).unwrap_or_else(|_| StyledText::from_plain_text(plain))
}

#[cfg(test)]
mod tests {
    use am_highlight::Kind;

    use super::{shebang, split};

    #[test]
    fn wrapped_rows_share_the_spans_of_their_line() {
        let first = [("ab".to_owned(), Kind::Keyword), ("cde".to_owned(), Kind::Plain)];
        let last = [("z".to_owned(), Kind::Text)];
        let found = split(&[(&first, 5), (&[], 0), (&last, 1)], &[3, 2, 0, 1]);
        let texts: Vec<Vec<&str>> =
            found.iter().map(|row| row.iter().map(|(text, _)| text.as_str()).collect()).collect();
        assert_eq!(texts, [vec!["ab", "c"], vec!["de"], vec![], vec!["z"]]);
    }

    #[test]
    fn scripts_without_an_extension_are_recognised_by_their_first_line() {
        assert_eq!(shebang("#!/bin/sh").as_deref(), Some("sh"));
        assert_eq!(shebang("#!/usr/bin/env python3").as_deref(), Some("python"));
        assert_eq!(shebang("#!/usr/bin/env -S bash").as_deref(), Some("-S"));
        assert_eq!(shebang("echo"), None);
    }
}
