//! 最後一則回覆的 markdown：切好的區塊放上畫面；網頁連結用瀏覽器開，指到檔案的用檔案畫面開。

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;

use slint::{ComponentHandle as _, StyledText};

use super::view::list;
use crate::actions::Context;
use crate::gui::highlight::{self, Languages};
use crate::gui::ui::{AppWindow, MarkdownBlock, MarkdownColumn, Reply};
use crate::gui::{Gui, inspector};
use am_core::paths;
use am_markdown::{Block, FILE_LINK};

/// 行內程式碼的顏色：深色與淺色底都讀得到
const CODE_COLOR: &str = "#c0662b";

/// 排版中的回覆：session 的資料夾與回覆裡指到的檔案
#[derive(Debug, Default)]
pub struct Links {
    directory: PathBuf,
    files: Vec<(PathBuf, u32)>,
    languages: Languages,
    /// 排版時停用的 plugin；改了要重排
    disabled: Vec<String>,
}

/// 回覆裡的連結指到哪裡；編號就是 `am-file:` 後面那個數字
#[derive(Debug, Default)]
pub struct State(RefCell<Links>);

/// 只認 session 資料夾裡的檔案（連結指到外面的不算）
fn inside(directory: &Path, relative: &str) -> Option<PathBuf> {
    let file = fs::canonicalize(directory.join(relative)).ok()?;
    let top = fs::canonicalize(directory).ok()?;
    (file.starts_with(top) && file.is_file()).then_some(file)
}

impl Links {
    fn file(&mut self, text: &str) -> Option<usize> {
        let (path, line) = am_markdown::location(text);
        let file = inside(&self.directory, path)?;
        self.files.push((file, line));
        self.files.len().checked_sub(1)
    }

    /// 解析不了的行內寫法（例如沒包起來的 `<tag>`）照原文顯示
    fn styled(&mut self, source: &str) -> StyledText {
        let decorated = am_markdown::decorate(source, CODE_COLOR, |text| self.file(text));
        StyledText::from_markdown(&decorated).unwrap_or_else(|_| StyledText::from_plain_text(source))
    }

    /// 列轉成欄
    fn table(&mut self, rows: &[Vec<String>]) -> (Vec<MarkdownColumn>, usize) {
        let width = rows.iter().map(Vec::len).max().unwrap_or_default();
        let columns = (0..width).map(|column| {
            let cells = rows.iter().enumerate().map(|(row, cells)| {
                let cell = cells.get(column).map_or("", String::as_str);
                if row == 0 && !cell.is_empty() { self.styled(&format!("**{cell}**")) } else { self.styled(cell) }
            });
            MarkdownColumn { cells: list(cells.collect()) }
        });
        (columns.collect(), rows.len())
    }

    fn code(&self, language: &str, text: &str) -> MarkdownBlock {
        let text = text.replace('\t', "    ");
        let lines: Vec<&str> = text.lines().collect();
        let spans = self.languages.color(language, &lines);
        let colored = spans.as_ref().is_some_and(|rows| rows.iter().any(|row| highlight::colored(row)));
        let styled = spans.filter(|_| colored).map(|rows| {
            let markup: Vec<String> = rows.iter().map(|row| highlight::markup(row)).collect();
            highlight::styled(&markup.join("\n"), &text)
        });
        MarkdownBlock {
            kind: 2,
            colored,
            styled: styled.unwrap_or_default(),
            text: text.into(),
            ..MarkdownBlock::default()
        }
    }

    fn block(&mut self, found: Block) -> MarkdownBlock {
        let kind = |kind| MarkdownBlock { kind, ..MarkdownBlock::default() };
        match found {
            Block::Text(source) => MarkdownBlock { styled: self.styled(&source), ..kind(0) },
            Block::Heading(level, text) => MarkdownBlock { level: level.into(), text: text.into(), ..kind(1) },
            Block::Code(language, text) => self.code(&language, &text),
            Block::Quote(source) => MarkdownBlock { styled: self.styled(&source), ..kind(3) },
            Block::Rule => kind(4),
            Block::Table(rows) => {
                let (columns, rows) = self.table(&rows);
                let rows = i32::try_from(rows).unwrap_or_default();
                MarkdownBlock { columns: list(columns), rows, ..kind(5) }
            }
        }
    }
}

/// 回覆或資料夾變了才重排：每次重讀都換掉的話，捲動位置會回到開頭
pub fn show(state: &State, window: &AppWindow, source: &str, directory: &Path, context: &Context) {
    let reply = window.global::<Reply<'_>>();
    let mut links = state.0.borrow_mut();
    let disabled = &context.config.plugins.disabled;
    if reply.get_source() == source && links.directory == directory && links.disabled == *disabled {
        return;
    }
    let languages = Languages::enabled(context);
    let disabled = disabled.clone();
    *links = Links { directory: directory.to_path_buf(), files: Vec::new(), languages, disabled };
    reply.set_source(source.into());
    let blocks = am_markdown::blocks(source).into_iter().map(|found| links.block(found)).collect();
    reply.set_blocks(list(blocks));
}

/// 回覆是 agent 寫的：網頁連結只開 `http(s)`，檔案只在本程式的檔案畫面裡看
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let clicked = Rc::clone(gui);
    window.global::<Reply<'_>>().on_open_link(move |link| {
        if link.starts_with("https://") || link.starts_with("http://") {
            drop(paths::command("/usr/bin/open").arg(link.as_str()).stdin(Stdio::null()).status());
            return;
        }
        let index = link.strip_prefix(FILE_LINK).and_then(|number| number.parse::<usize>().ok());
        let target = index.and_then(|index| clicked.reply.0.borrow().files.get(index).cloned());
        if let Some((file, line)) = target {
            inspector::show_file(&clicked, &file, line);
        }
    });
}
