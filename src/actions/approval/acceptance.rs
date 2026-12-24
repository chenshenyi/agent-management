//! 驗收（`acceptance:*`）：自己一個 extension，卡片與清單沿用核可的。附圖與它的縮圖只有驗收有。

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use am_device::{checked_app, checked_url};

use super::refused;
use crate::actions::worktree::device::card_platform;
use crate::actions::{Context, plugins};
use crate::model::approval::Item;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

pub const PLUGIN: &str = "acceptance";
/// 要使用者在真的裝置上試的；本程式不安裝、也不驗證，只排隊與記下結果
pub const REAL_DEVICE: &str = "acceptance:real-device";
/// 一張卡片最多附幾張、每張多大
const IMAGE_COUNT: usize = 6;
const IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// 縮圖的長邊（像素）
const THUMBNAIL: &str = "480";

pub fn is_acceptance(name: &str) -> bool {
    name.starts_with("acceptance:")
}

/// 提出驗收前確認 extension 沒被移除；別的分類不管
pub(super) fn require(context: &Context, name: &str) -> Outcome {
    if is_acceptance(name) { plugins::require(context, PLUGIN) } else { Ok(()) }
}

/// 附圖只給驗收卡片：別的分類會送出去，卡片上看到的就要是送出的。回傳絕對路徑
pub(super) fn checked_images(name: &str, files: &[String]) -> Outcome<Vec<String>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    if !is_acceptance(name) {
        return refused(tr("Only acceptance cards can have images (--attach)"));
    }
    if files.len() > IMAGE_COUNT {
        return refused(trf!("At most {count} images", count = IMAGE_COUNT));
    }
    files
        .iter()
        .map(|file| {
            let full = fs::canonicalize(file)
                .map_err(|error| Problem::io(tr("open the attachment"), Path::new(file), &error))?;
            let size = fs::metadata(&full).map_err(|error| Problem::io(tr("read"), &full, &error))?.len();
            let mut start = [0; 8];
            let read = File::open(&full).and_then(|mut opened| opened.read(&mut start));
            let count = read.map_err(|error| Problem::io(tr("read"), &full, &error))?;
            if size > IMAGE_BYTES || image_extension(start.get(..count).unwrap_or_default()).is_none() {
                return refused(trf!("Not a PNG or JPEG image of at most 20 MB: {file}", file));
            }
            Ok(full.to_string_lossy().into_owned())
        })
        .collect()
}

/// 照開頭的位元組認圖片
fn image_extension(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if start.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else {
        None
    }
}

/// 模擬器驗收卡片的 `--target`：要開的網址，或要啟動的 App 代號
pub(super) fn check_device_target(name: &str, target: &str) -> Outcome {
    if card_platform(name).is_none() || target.is_empty() {
        return Ok(());
    }
    let found = if target.contains(':') { checked_url(target) } else { checked_app(target) };
    found.map(drop).map_err(Problem::Refused)
}

/// 把附的圖片複製到本程式的資料位置，內容換成檔名；另外做一張縮圖給卡片畫
pub(super) fn attach(context: &Context, item: &mut Item) -> Outcome {
    if item.content.images.is_empty() {
        return Ok(());
    }
    let folder = context.approvals.image_folder(&item.id);
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    for (number, file) in item.content.images.iter_mut().enumerate() {
        let source = PathBuf::from(file.as_str());
        let bytes = fs::read(&source).map_err(|error| Problem::io(tr("read"), &source, &error))?;
        let extension = image_extension(&bytes).unwrap_or("png");
        let name = format!("{}.{extension}", number.saturating_add(1));
        let copy = folder.join(&name);
        fs::write(&copy, bytes).map_err(|error| Problem::io(tr("write"), &copy, &error))?;
        let mut shrink = paths::command("sips");
        shrink.args(["-s", "format", "png", "-Z", THUMBNAIL]).arg(&copy).arg("--out").arg(thumbnail(&copy));
        // 做不出縮圖時卡片畫原圖
        drop(am_forge::execute(shrink, None));
        *file = name;
    }
    Ok(())
}

/// 圖片的縮圖放在旁邊
pub fn thumbnail(image: &Path) -> PathBuf {
    image.with_extension("thumbnail.png")
}
