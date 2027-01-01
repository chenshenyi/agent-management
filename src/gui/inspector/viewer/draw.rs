//! 檔案與 diff 的行排成畫面上的列：上色、折行、收合的檔案、檔案卡片的邊緣。

use std::collections::BTreeSet;
use std::ptr;

use slint::{SharedString, StyledText};

use super::super::super::Gui;
use super::super::super::highlight::{self, Palette, Spans};
use super::super::super::main::view::splice;
use super::super::super::ui::ViewRow;
use super::super::with_window;
use super::page::thread;
use super::{Content, Source, code, comments, current_languages, hunks, page, preview};
use am_diff::{Kind, Line};

/// 檔案之間的空隙（畫面上是一小段空白，不屬於任何檔案卡片）
fn gap() -> ViewRow {
    ViewRow { kind: 5, ..ViewRow::default() }
}

fn row(line: &Line, spans: &Spans, palette: &Palette, collapsed: &BTreeSet<String>, edge: i32) -> ViewRow {
    let number = |one: Option<usize>| one.map_or_else(SharedString::new, |value| value.to_string().into());
    let colored = highlight::colored(spans);
    let text = line.text.replace('\t', "    ");
    ViewRow {
        colored,
        styled: if colored {
            highlight::styled(&highlight::markup(spans, palette), &text)
        } else {
            StyledText::default()
        },
        edge,
        old: number(line.old),
        // 只看內容時行號放在左欄那一側就好
        new: number(line.new),
        text: text.into(),
        path: if line.kind == Kind::File { line.text.as_str().into() } else { SharedString::new() },
        open: line.kind == Kind::File && !collapsed.contains(&line.text),
        suggested: false,
        other: false,
        kind: match line.kind {
            Kind::Context => 0,
            Kind::Added => 1,
            Kind::Removed => 2,
            Kind::Note => 3,
            Kind::File => 4,
        },
        ..ViewRow::default()
    }
}

/// 把行排成畫面上的列；`at` 是要標出的行，回傳它變成第幾列
fn cards(
    lines: &[Line],
    colors: &[Spans],
    palette: &Palette,
    collapsed: &BTreeSet<String>,
    boxed: bool,
    at: Option<usize>,
) -> (Vec<ViewRow>, Option<usize>) {
    let mut rows = Vec::with_capacity(lines.len());
    let mut highlight = None;
    for (index, line) in lines.iter().enumerate() {
        let top = boxed && line.kind == Kind::File;
        let bottom = boxed && lines.get(index.saturating_add(1)).is_none_or(|next| next.kind == Kind::File);
        if top && index > 0 {
            rows.push(gap());
        }
        if at == Some(index) {
            highlight = Some(rows.len());
        }
        let spans = colors.get(index).cloned().unwrap_or_default();
        rows.push(row(line, &spans, palette, collapsed, i32::from(top) + 2 * i32::from(bottom)));
    }
    (rows, highlight)
}

/// 顯示中的每一列（收合、折行之後）的上色片段
fn row_colors(content: &Content, shown: &[&Line], wrapped: &[Line]) -> Vec<Spans> {
    let mut all = content.lines.iter().zip(&content.colors);
    let originals: Vec<(&[(String, am_highlight::Kind)], usize)> = shown
        .iter()
        .map(|&line| {
            let spans = all.find(|(one, _)| ptr::eq(*one, line)).map_or(&[][..], |(_, spans)| spans);
            (spans, line.text.replace('\t', "    ").chars().count())
        })
        .collect();
    let widths: Vec<usize> = wrapped.iter().map(|one| one.text.replace('\t', "    ").chars().count()).collect();
    highlight::split(&originals, &widths)
}

/// 照目前的寬度與收合狀態重排顯示（折行、收合的檔案），標出要找的那一行
pub fn render(gui: &Gui) {
    code::repaint(gui);
    // 顏色取現在的（換了主題要跟著換）
    let languages = current_languages(gui);
    let palette = languages.palette.clone();
    with_window(gui, |window, inspector| {
        if let Some(shown) = &mut gui.inspector.borrow_mut().view.preview {
            preview::draw(window, shown, &languages);
        }
        let state = gui.inspector.borrow();
        if let Some(Source::Thread(shown)) = &state.viewing {
            return thread::draw(window, shown, &languages);
        }
        if matches!(state.viewing, Some(Source::Page(_))) {
            return page::fill(window, &languages, true);
        }
        let content = &state.view;
        let shown = am_diff::visible(&content.lines, &content.collapsed);
        let mut wrapped = if inspector.get_wrap_lines() {
            am_diff::wrap(&shown, content.columns)
        } else {
            shown.iter().map(|&line| line.clone()).collect()
        };
        let mut colors = row_colors(content, &shown, &wrapped);
        let diff = matches!(state.viewing, Some(Source::Diff { .. }));
        if diff {
            hunks::join_headers(&mut wrapped, &mut colors);
        }
        let columns = wrapped.iter().map(|one| one.text.chars().count()).max().unwrap_or_default();
        inspector.set_view_columns(i32::try_from(columns).unwrap_or(i32::MAX));
        let files = content.lines.iter().filter(|one| one.kind == Kind::File).count();
        inspector.set_view_files(i32::try_from(files).unwrap_or_default());
        // 折行之後列數和行號不再一樣：高亮與捲動用「第幾列」
        let wanted = usize::try_from(content.target).ok().filter(|&number| number > 0);
        let at = wanted.and_then(|number| wrapped.iter().position(|one| one.new == Some(number)));
        // 有檔案標頭時每個檔案是一張卡片：標頭是上緣、最後一行是下緣，檔案之間插一段空隙
        let (mut rows, highlight) = cards(&wrapped, &colors, &palette, &content.collapsed, files > 0, at);
        content.blame.dress(&mut rows);
        if diff {
            hunks::number(&mut rows, content.hunks.len());
        }
        let (viewing, target) = (state.viewing.as_ref(), state.target.as_ref());
        let (rows, highlight) =
            comments::decorate(window, &state.comments, content, viewing, target, (rows, highlight));
        inspector.set_view_highlight(highlight.map_or(0, |index| i32::try_from(index.saturating_add(1)).unwrap_or(0)));
        splice(&inspector.get_view_lines(), rows, |model| inspector.set_view_lines(model));
    });
}
