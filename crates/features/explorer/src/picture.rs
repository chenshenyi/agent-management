//! 圖片與 PDF 第一頁變成畫得出來的像素。PNG、JPEG 自己解；其他格式與 PDF 交給 macOS 內建的 `sips` 轉成 PNG，不多帶解碼器。

use std::fs;
use std::path::Path;

use am_core::locale::tr;
use am_core::paths;
use image::imageops::thumbnail;
use image::{DynamicImage, ImageDecoder as _, ImageReader};

/// 比這大的檔案不在畫面上讀
const FILE_LIMIT: u64 = 50 * 1024 * 1024;
/// 長邊超過這個就縮小：畫面上看不出差別，記憶體差很多
pub const LONGEST: u32 = 4096;
/// PDF 是向量，要指定轉成多大；約是一般視窗寬度的兩倍
const PAGE_LONGEST: &str = "2400";

/// 怎麼顯示
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Picture,
    /// 只有第一頁
    Page,
    /// SVG：由畫面照大小重畫
    Vector,
}

/// 照副檔名；不是圖片就是 `None`
#[must_use]
pub fn kind(path: &Path) -> Option<Kind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "ico"
        | "icns" => Some(Kind::Picture),
        "pdf" => Some(Kind::Page),
        "svg" => Some(Kind::Vector),
        _ => None,
    }
}

/// 解好的圖，每個像素四個位元組（RGBA）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
    /// 檔案裡原本的大小；縮小過就跟上面不同
    pub original: (u32, u32),
    /// 有透明的地方
    pub transparent: bool,
}

fn decode(file: &Path, limit: u32) -> Result<Pixels, String> {
    let text = |error: &dyn ToString| error.to_string();
    let reader = ImageReader::open(file).map_err(|error| text(&error))?;
    let reader = reader.with_guessed_format().map_err(|error| text(&error))?;
    let mut decoder = reader.into_decoder().map_err(|error| text(&error))?;
    // 手機直拍的照片靠這個轉正；讀不到就照原樣
    let orientation = decoder.orientation().ok();
    let mut whole = DynamicImage::from_decoder(decoder).map_err(|error| text(&error))?;
    if let Some(orientation) = orientation {
        whole.apply_orientation(orientation);
    }
    let whole = whole.into_rgba8();
    let original = whole.dimensions();
    let longest = original.0.max(original.1);
    let shown = if longest > limit {
        let fit = |side: u32| {
            let scaled = u64::from(side).saturating_mul(u64::from(limit)).checked_div(u64::from(longest));
            scaled.and_then(|short| u32::try_from(short).ok()).unwrap_or(limit).max(1)
        };
        thumbnail(&whole, fit(original.0), fit(original.1))
    } else {
        whole
    };
    let (width, height) = shown.dimensions();
    let transparent = shown.pixels().any(|pixel| pixel.0.last() != Some(&u8::MAX));
    Ok(Pixels { width, height, bytes: shown.into_raw(), original, transparent })
}

/// `sips` 只會寫成檔案，用完就刪
fn convert(file: &Path, longest: Option<&str>, scratch: &Path, limit: u32) -> Result<Pixels, String> {
    if let Some(folder) = scratch.parent() {
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let mut command = paths::command("/usr/bin/sips");
    command.args(["-s", "format", "png"]);
    if let Some(longest) = longest {
        command.args(["-Z", longest]);
    }
    let done = command.arg(file).arg("--out").arg(scratch).output().map_err(|error| error.to_string())?;
    let converted = if done.status.success() && scratch.is_file() {
        decode(scratch, limit)
    } else {
        Err(tr("macOS could not read this file").to_owned())
    };
    // 沒寫出來時本來就沒有檔案可刪
    fs::remove_file(scratch).unwrap_or_default();
    converted
}

/// PDF 沒畫的地方是透明的：疊在白紙上，跟印出來一樣，不隨主題變
fn on_paper(mut page: Pixels) -> Pixels {
    for [red, green, blue, alpha] in page.bytes.as_chunks_mut::<4>().0 {
        let clear = u8::MAX - *alpha;
        for color in [red, green, blue] {
            let mixed = (u16::from(*color) * u16::from(*alpha)).div_ceil(u16::from(u8::MAX));
            *color = u8::try_from(mixed).unwrap_or(u8::MAX).saturating_add(clear);
        }
        *alpha = u8::MAX;
    }
    page.transparent = false;
    page
}

/// `scratch` 是轉檔時暫放的檔案，每次呼叫要給不同的；長邊超過 `limit` 就縮小（一般用 [`LONGEST`]）
///
/// # Errors
///
/// 檔案太大、讀不到或不是它的副檔名說的格式
pub fn read(file: &Path, scratch: &Path, limit: u32) -> Result<Pixels, String> {
    let size = fs::metadata(file).map_err(|error| error.to_string())?.len();
    if size > FILE_LIMIT {
        return Err(tr("The file is too large; open it in an app").to_owned());
    }
    if kind(file) == Some(Kind::Page) {
        return convert(file, Some(PAGE_LONGEST), scratch, limit).map(on_paper);
    }
    let own =
        file.extension().is_some_and(|one| ["png", "jpg", "jpeg"].iter().any(|own| one.eq_ignore_ascii_case(own)));
    if own { decode(file, limit) } else { convert(file, None, scratch, limit) }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use image::{Rgba, RgbaImage};

    use super::{Kind, LONGEST, Pixels, kind, on_paper, read};

    #[test]
    fn the_extension_decides_how_it_is_shown() {
        let of = |name: &str| kind(Path::new(name));
        assert_eq!(
            (of("a.PNG"), of("a.pdf"), of("a.svg")),
            (Some(Kind::Picture), Some(Kind::Page), Some(Kind::Vector))
        );
        assert_eq!((of("a.rs"), of("png")), (None, None));
    }

    #[test]
    fn pictures_are_decoded_and_huge_ones_shrink() {
        let root = tempfile::tempdir().unwrap();
        let scratch = root.path().join("cache/one.png");
        let small = root.path().join("small.png");
        RgbaImage::from_pixel(3, 2, Rgba([255, 0, 0, 128])).save(&small).unwrap();
        let found = read(&small, &scratch, LONGEST).unwrap();
        assert_eq!((found.width, found.height, found.transparent), (3, 2, true));
        assert_eq!(found.bytes.get(..4), Some(&[255, 0, 0, 128][..]));

        let wide = root.path().join("wide.png");
        RgbaImage::from_pixel(8192, 10, Rgba([0, 0, 0, 255])).save(&wide).unwrap();
        let shrunk = read(&wide, &scratch, LONGEST).unwrap();
        assert_eq!((shrunk.width, shrunk.height, shrunk.original), (4096, 5, (8192, 10)));
        assert!(!shrunk.transparent);
    }

    #[test]
    fn a_page_is_laid_on_white_paper() {
        let bytes = vec![0, 0, 0, 0, 0, 0, 0, 255, 200, 0, 0, 128];
        let page = on_paper(Pixels { width: 3, height: 1, bytes, original: (3, 1), transparent: true });
        assert_eq!(page.bytes, [255, 255, 255, 255, 0, 0, 0, 255, 228, 127, 127, 255]);
        assert!(!page.transparent);
    }

    #[test]
    fn other_formats_go_through_the_system_and_leave_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let scratch = root.path().join("cache/one.png");
        let source = root.path().join("a.png");
        RgbaImage::from_pixel(40, 20, Rgba([0, 0, 255, 255])).save(&source).unwrap();
        for (name, format) in [("a.gif", "gif"), ("a.pdf", "pdf")] {
            let file = root.path().join(name);
            let mut make = Command::new("/usr/bin/sips");
            make.args(["-s", "format", format]).arg(&source).arg("--out").arg(&file);
            assert!(make.output().unwrap().status.success());
            let found = read(&file, &scratch, LONGEST).unwrap();
            assert_eq!(found.width, found.height * 2, "{name}");
        }
        let broken = root.path().join("broken.gif");
        fs::write(&broken, "not a picture").unwrap();
        assert!(read(&broken, &scratch, LONGEST).is_err());
        assert!(!scratch.exists());
    }
}
