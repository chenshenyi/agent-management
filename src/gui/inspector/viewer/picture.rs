//! 檔案畫面裡的圖片與 PDF 第一頁：在背景解成像素，回到畫面執行緒才變成 Slint 的圖。

use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer, SharedString};

use super::super::super::ui::Inspector;
use crate::model::plugins::size_text;
use am_core::locale::tr;
use am_core::paths::Local;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::picture::{Kind, kind, read as pixels};

/// SVG 是文字，跟文字檔用同一個上限（讀文字時會擋），這裡不另外擋
pub enum Picture {
    Pixels { buffer: SharedPixelBuffer<Rgba8Pixel>, original: (u32, u32), transparent: bool, page: bool, size: u64 },
    Vector(Vec<u8>),
}

/// 透明處的格子一格多大（像素）
const TILE: u32 = 8;

/// 轉檔暫放的檔案；連點幾個檔案時背景會同時轉，名稱不能一樣
pub fn scratch(paths: &Local) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    paths.cache().join("preview").join(format!("{}-{number}.png", process::id()))
}

/// 不是圖片就是 `None`
pub fn read(file: &Path, scratch: &Path) -> Outcome<Option<Picture>> {
    let failed = |error: &dyn ToString| Problem::io(tr("read"), file, &error.to_string());
    let page = match kind(file) {
        None => return Ok(None),
        Some(Kind::Vector) => {
            return fs::read(file).map(|bytes| Some(Picture::Vector(bytes))).map_err(|error| failed(&error));
        }
        Some(found) => found == Kind::Page,
    };
    let size = fs::metadata(file).map_err(|error| failed(&error))?.len();
    let found = pixels(file, scratch).map_err(|error| failed(&error))?;
    let buffer = SharedPixelBuffer::clone_from_slice(&found.bytes, found.width, found.height);
    Ok(Some(Picture::Pixels { buffer, original: found.original, transparent: found.transparent, page, size }))
}

/// 黑的白的都看得清楚的灰色格子
fn backdrop() -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(TILE.saturating_mul(2), TILE.saturating_mul(2));
    let width = usize::try_from(TILE).unwrap_or(1);
    for (index, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (across, down) = (index.div_euclid(width).rem_euclid(2), index.div_euclid(width.pow(2) * 2));
        let shade = if across == down { 0x90 } else { 0x78 };
        *pixel = Rgba8Pixel::new(shade, shade, shade, u8::MAX);
    }
    Image::from_rgba8(buffer)
}

/// 放上畫面；回傳標題底下的說明
pub fn show(inspector: &Inspector<'_>, picture: Picture) -> SharedString {
    let (image, transparent, page, vector, note) = match picture {
        Picture::Pixels { buffer, original: (width, height), transparent, page, size } => {
            let size = size_text(size);
            let note =
                if page { trf!("First page only · {size}", size) } else { format!("{width} × {height} · {size}") };
            (Image::from_rgba8(buffer), transparent, page, false, note)
        }
        Picture::Vector(bytes) => match Image::load_from_svg_data(&bytes) {
            Ok(image) => (image, true, false, true, size_text(bytes.len().try_into().unwrap_or(u64::MAX))),
            // 畫不出來就照文字看
            Err(_) => return tr("This SVG cannot be drawn; this is its source").into(),
        },
    };
    inspector.set_view_image(image);
    inspector.set_view_backdrop(backdrop());
    inspector.set_view_transparent(transparent);
    inspector.set_view_page(page);
    inspector.set_view_vector(vector);
    inspector.set_view_picture(true);
    note.into()
}

/// 換別的內容或關掉時放掉圖，不佔著記憶體
pub fn clear(inspector: &Inspector<'_>) {
    inspector.set_view_picture(false);
    inspector.set_view_vector(false);
    inspector.set_view_source(false);
    inspector.set_view_image(Image::default());
}
