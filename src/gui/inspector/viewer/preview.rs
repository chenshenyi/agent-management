//! 檔案畫面裡排版好的 markdown 檔：在背景切成區塊、讀好本機的圖，回到畫面執行緒才變成畫面上的區塊。

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle as _, Image, Rgba8Pixel, SharedPixelBuffer};

use super::super::super::Gui;
use super::super::super::highlight::Languages;
use super::super::super::main::conversation::reply::Links;
use super::super::super::main::view::sync;
use super::super::super::ui::{AppWindow, MarkdownBlock, Preview as Page};
use super::super::show_file;
use super::picture::scratch;
use crate::actions::Context;
use am_explorer::picture::{Kind, kind, read as pixels};
use am_markdown::{Block, Part, document};

pub const PLUGIN: &str = "markdown-preview";
/// 比這長的先給原始碼：排版在畫面執行緒做，太長會頓一下
const COMFORTABLE: usize = 256 * 1024;
/// 圖的長邊；兩倍解析度的畫面上看不出縮過
const LONGEST: u32 = 1600;
/// 最多畫幾張圖，再多的是連結：每張約佔 6 MB 記憶體
const PICTURES: usize = 30;

#[derive(Debug, Clone)]
enum Drawing {
    Pixels(SharedPixelBuffer<Rgba8Pixel>),
    Vector(Vec<u8>),
}

#[derive(Debug, Clone)]
enum Piece {
    Block(Block),
    Picture(String, Drawing),
}

/// 一份切好的檔案
#[derive(Debug, Default)]
pub struct Preview {
    /// 連結只指到這個資料夾裡
    directory: PathBuf,
    /// 檔案所在的資料夾
    base: PathBuf,
    pieces: Vec<Piece>,
    /// 太長，先給原始碼
    pub long: bool,
    /// 畫上去時用的語言與連結；換了主題要重畫
    drawn: Option<(Arc<Languages>, Links)>,
}

fn is_markdown(file: &Path) -> bool {
    file.extension().is_some_and(|one| ["md", "markdown"].iter().any(|known| one.eq_ignore_ascii_case(known)))
}

fn load(context: &Context, file: &Path) -> Option<Drawing> {
    match kind(file)? {
        Kind::Vector => fs::read(file).ok().map(Drawing::Vector),
        Kind::Picture => {
            let found = pixels(file, &scratch(&context.local), LONGEST).ok()?;
            Some(Drawing::Pixels(SharedPixelBuffer::clone_from_slice(&found.bytes, found.width, found.height)))
        }
        Kind::Page => None,
    }
}

/// 不是 markdown 檔，或移除了這個 plugin，是 `None`。`top` 是選到的資料夾所在的 repo（或資料夾本身）
pub fn read(context: &Context, file: &Path, top: Option<&Path>, text: &str) -> Option<Preview> {
    if !is_markdown(file) || !context.enabled(PLUGIN) {
        return None;
    }
    let base = file.parent()?.to_path_buf();
    // 選到的資料夾以外的檔案（使用者的 `CLAUDE.md`）只看得到自己旁邊的
    let directory = top.filter(|top| base.starts_with(top)).unwrap_or(&base).to_path_buf();
    let links = Links::of(directory.clone(), base.clone(), Arc::default());
    let mut left = PICTURES;
    let mut pieces = Vec::new();
    for part in document(text) {
        pieces.push(match part {
            Part::Block(block) => Piece::Block(block),
            Part::Picture(alt, source) => {
                let drawing = links.find(&source).filter(|_| left > 0).and_then(|found| load(context, &found));
                left = left.saturating_sub(usize::from(drawing.is_some()));
                if let Some(drawing) = drawing {
                    Piece::Picture(alt, drawing)
                } else {
                    let label = am_markdown::escape(if alt.is_empty() { &source } else { &alt });
                    Piece::Block(Block::Text(format!("[{label}](<{source}>)")))
                }
            }
        });
    }
    Some(Preview { directory, base, pieces, long: text.len() > COMFORTABLE, drawn: None })
}

fn image(alt: &str, drawing: Drawing) -> MarkdownBlock {
    let image = match drawing {
        Drawing::Pixels(buffer) => Image::from_rgba8(buffer),
        Drawing::Vector(bytes) => Image::load_from_svg_data(&bytes).unwrap_or_default(),
    };
    MarkdownBlock { kind: 6, text: alt.into(), image, ..MarkdownBlock::default() }
}

/// 放上畫面；內容與主題都沒變就不動。原地改，重讀時捲動位置不動
pub fn draw(window: &AppWindow, preview: &mut Preview, languages: &Arc<Languages>) {
    if preview.drawn.as_ref().is_some_and(|(used, _)| Arc::ptr_eq(used, languages)) {
        return;
    }
    let mut links = Links::of(preview.directory.clone(), preview.base.clone(), Arc::clone(languages));
    let blocks = preview.pieces.iter().cloned().map(|piece| match piece {
        Piece::Block(block) => links.block(block),
        Piece::Picture(alt, drawing) => image(&alt, drawing),
    });
    let page = window.global::<Page<'_>>();
    sync(&page.get_blocks(), blocks.collect(), PartialEq::eq, |model| page.set_blocks(model));
    preview.drawn = Some((Arc::clone(languages), links));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let clicked = Rc::clone(gui);
    window.global::<Page<'_>>().on_open_link(move |link| {
        let target = {
            let state = clicked.inspector.borrow();
            let drawn = state.view.preview.as_ref().and_then(|preview| preview.drawn.as_ref());
            drawn.and_then(|(_, links)| links.target(&link))
        };
        if let Some((file, line)) = target {
            show_file(&clicked, &file, line);
        }
    });
}
