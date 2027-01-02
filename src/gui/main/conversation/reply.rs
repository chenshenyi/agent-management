//! 最後一則回覆的 markdown：切好的區塊放上畫面；網頁連結用瀏覽器開，指到檔案的見 [`links`]。

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle as _, SharedString, StyledText};

use super::{diagram, links};
use crate::gui::highlight::{self, Languages};
use crate::gui::main::view::{list, sync};
use crate::gui::ui::{AppWindow, MarkdownBlock, MarkdownColumn, Reply};
use crate::gui::{Gui, inspector};
use am_chat::refs::Item;
use am_core::paths;
use am_markdown::{Block, Column, FILE_LINK, Marker, Place};

/// 排版中的一份 markdown：指到的檔案都要在 `directory` 裡，只有對話（[`Self::anywhere`]）例外
#[derive(Debug, Default)]
pub struct Links {
    directory: PathBuf,
    /// 相對路徑先從這裡找，再從 `directory` 找；空的是只從 `directory`
    base: PathBuf,
    files: Vec<(PathBuf, u32)>,
    /// 對話裡的：資料夾外的檔案與資料夾也算（[`links::find`]）
    anywhere: bool,
    /// 這一問附的引用
    refs: Vec<Item>,
    /// 排版時用的語言；換了一份要重排
    languages: Arc<Languages>,
}

/// 回覆裡的連結指到哪裡；編號就是 `am-file:` 後面那個數字
#[derive(Debug, Default)]
pub struct State(RefCell<Links>);

impl State {
    /// 這一問附的第 `index` 項，與相對路徑從哪裡算
    pub fn attached(&self, index: i32) -> Option<(PathBuf, Item)> {
        let links = self.0.borrow();
        let found = links.refs.get(usize::try_from(index).ok()?)?;
        Some((links.directory.clone(), found.clone()))
    }
}

/// 只認資料夾裡的檔案（連結指到外面的不算）
fn inside(directory: &Path, relative: &str) -> Option<PathBuf> {
    let file = fs::canonicalize(directory.join(relative)).ok()?;
    let top = fs::canonicalize(directory).ok()?;
    (file.starts_with(top) && file.is_file()).then_some(file)
}

impl Links {
    /// 一份檔案裡的連結：相對它所在的資料夾 `base`
    pub const fn of(directory: PathBuf, base: PathBuf, languages: Arc<Languages>) -> Self {
        Self { directory, base, files: Vec::new(), languages, anywhere: false, refs: Vec::new() }
    }

    /// 網頁連結用瀏覽器開，只開 `http(s)`；檔案只在本程式的檔案畫面裡看
    pub fn target(&self, link: &str) -> Option<(PathBuf, u32)> {
        if link.starts_with("https://") || link.starts_with("http://") {
            drop(paths::command("/usr/bin/open").arg(link).stdin(Stdio::null()).status());
            return None;
        }
        let index = link.strip_prefix(FILE_LINK)?.parse::<usize>().ok()?;
        self.files.get(index).cloned()
    }

    /// `text` 寫的是哪個檔案
    pub fn find(&self, text: &str) -> Option<PathBuf> {
        if self.anywhere {
            return links::find(&self.directory, text);
        }
        if self.base.as_os_str().is_empty() {
            return inside(&self.directory, text);
        }
        // 檔案裡的連結可以帶標題（`a.md#title`）、把空格寫成 `%20`，`/` 開頭是從 repo 根目錄算
        let path = text.split('#').next().unwrap_or_default().replace("%20", " ");
        let below = self.base.strip_prefix(&self.directory).unwrap_or(&self.base).join(&path);
        let near = (!path.starts_with('/')).then(|| inside(&self.directory, &below.to_string_lossy())).flatten();
        near.or_else(|| inside(&self.directory, path.trim_start_matches('/')))
    }

    fn file(&mut self, text: &str) -> Option<usize> {
        let (path, line) = am_markdown::location(text);
        let file = self.find(path)?;
        self.files.push((file, line));
        self.files.len().checked_sub(1)
    }

    /// 解析不了的行內寫法（例如沒包起來的 `<tag>`）照原文顯示
    fn styled(&mut self, source: &str) -> StyledText {
        let languages = Arc::clone(&self.languages);
        let decorated = am_markdown::decorate(source, &languages.palette.inline_code, |text| self.file(text));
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
        let source = SharedString::from(text);
        let text = text.replace('\t', "    ");
        let lines: Vec<&str> = text.lines().collect();
        let spans = self.languages.color(language, &lines);
        let colored = spans.as_ref().is_some_and(|rows| rows.iter().any(|row| highlight::colored(row)));
        let styled = spans.filter(|_| colored).map(|rows| {
            let markup: Vec<String> = rows.iter().map(|row| highlight::markup(row, &self.languages.palette)).collect();
            highlight::styled(&markup.join("\n"), &text)
        });
        // 畫得出來的 mermaid 區塊顯示成圖，原文照樣帶著給「看原始碼」
        let picture = language.eq_ignore_ascii_case("mermaid").then(|| diagram::picture(&source)).flatten();
        MarkdownBlock {
            kind: if picture.is_some() { 7 } else { 2 },
            image: picture.unwrap_or_default(),
            colored,
            styled: styled.unwrap_or_default(),
            text: text.into(),
            source,
            ..MarkdownBlock::default()
        }
    }

    pub fn block(&mut self, found: Block) -> MarkdownBlock {
        let kind = |kind| MarkdownBlock { kind, ..MarkdownBlock::default() };
        match found {
            Block::Text(source) => MarkdownBlock { styled: self.styled(&source), ..kind(0) },
            Block::Heading(level, text) => MarkdownBlock { level: level.into(), text: text.into(), ..kind(1) },
            Block::Code(language, text) => self.code(&language, &text),
            Block::Listed(place, inner) => listed(self.block(*inner), &place),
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

/// 符號欄的寬度，單位是內文字級
fn width(column: Column) -> f32 {
    match column {
        Column::Bullet => 1.4,
        Column::Task => 1.7,
        Column::Number(digits) => 0.62f32.mul_add(digits.into(), 0.9),
    }
}

/// 清單裡的一塊：往內縮多少、符號欄多寬、畫什麼符號
fn listed(block: MarkdownBlock, place: &Place) -> MarkdownBlock {
    let (marker, tick) = match place.marker {
        Some(Marker::Bullet) => (if place.outer.len().is_multiple_of(2) { "•" } else { "◦" }.to_owned(), 0),
        Some(Marker::Number(number)) => (format!("{number}."), 0),
        Some(Marker::Task(done)) => (String::new(), if done { 2 } else { 1 }),
        None => (String::new(), 0),
    };
    let indent = place.outer.iter().copied().map(width).sum();
    MarkdownBlock { indent, column: width(place.column), marker: marker.into(), tick, ..block }
}

/// 不在對話頁上的一段文字（旁問的答案）；裡面的檔案不做成連結，連結的編號是對話頁的
pub fn blocks(text: &str, languages: &Arc<Languages>) -> Vec<MarkdownBlock> {
    let mut links = Links { languages: Arc::clone(languages), ..Links::default() };
    am_markdown::blocks(text).into_iter().map(|found| links.block(found)).collect()
}

/// 回覆或資料夾變了才重排：每次重讀都換掉的話，捲動位置會回到開頭
pub fn show(
    state: &State,
    window: &AppWindow,
    (question, refs, replies, plan): (&str, &[Item], &[String], &str),
    directory: &Path,
    languages: &Arc<Languages>,
) {
    let reply = window.global::<Reply<'_>>();
    let mut links = state.0.borrow_mut();
    refs.clone_into(&mut links.refs);
    // 用不會出現在文字裡的分隔字元接起來當快取的鍵
    let source = format!("{question}\u{1d}{plan}\u{1d}{}", replies.join("\u{1e}"));
    if reply.get_source() == source.as_str() && links.directory == directory && Arc::ptr_eq(&links.languages, languages)
    {
        return;
    }
    let languages = Arc::clone(languages);
    *links = Links {
        directory: directory.to_path_buf(),
        languages,
        anywhere: true,
        refs: refs.to_vec(),
        ..Links::default()
    };
    reply.set_source(source.into());
    // 送出的訊息也照 markdown 排；跟回覆共用同一份檔案連結編號
    let asked: Vec<MarkdownBlock> = am_markdown::blocks(question).into_iter().map(|found| links.block(found)).collect();
    sync(&reply.get_question_blocks(), asked, PartialEq::eq, |model| reply.set_question_blocks(model));
    let planned: Vec<MarkdownBlock> = am_markdown::blocks(plan).into_iter().map(|found| links.block(found)).collect();
    sync(&reply.get_plan_blocks(), planned, PartialEq::eq, |model| reply.set_plan_blocks(model));
    // 一則一則切，沒收尾的程式碼區塊才不會吃到下一則；之間畫分隔線
    let mut blocks = Vec::new();
    for (index, one) in replies.iter().enumerate() {
        if index > 0 {
            blocks.push(links.block(Block::Rule));
        }
        blocks.extend(am_markdown::blocks(one).into_iter().map(|found| links.block(found)));
    }
    // 原地改：回覆一段段長出來時捲動位置不動
    sync(&reply.get_blocks(), blocks, PartialEq::eq, |model| reply.set_blocks(model));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let copied = Rc::clone(gui);
    window.global::<Reply<'_>>().on_copy(move |text| inspector::copy_text(&copied, &text));
    let clicked = Rc::clone(gui);
    window.global::<Reply<'_>>().on_open_link(move |link| {
        let target = clicked.reply.0.borrow().target(&link);
        if let Some((file, line)) = target {
            links::open(&clicked, file, line);
        }
    });
}
