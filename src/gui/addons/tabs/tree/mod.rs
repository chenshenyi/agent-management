//! 資料夾樹與檔案清單的列，畫它們的分頁共用：檔案照資料夾列或平行列（[`list`]）、
//! 資料夾 → session → 項目的分組（[`Tree`]），與各種列長什麼樣子。路徑怎麼變成樹在 `am_explorer::outline`。

mod group;
mod list;

use am_explorer::kind;
use am_explorer::outline::split;
use am_plugin::TabRow;

pub(super) use group::{Place, Tree};
pub(super) use list::{Shape, fold, folder_of, list, within};

/// 資料夾列的圖示名稱：畫面照展開與否換樣子
const FOLDER: &str = "folder";

/// 檔案的列：樹裡只寫樹給的名稱（`named`），平行列出時檔名在前、所在資料夾在後。
/// `row` 沒指定圖示就照檔名分類
pub(super) fn file(row: TabRow, path: &str, named: Option<&str>) -> TabRow {
    let (name, folder) = split(path);
    let icon = if row.icon.is_empty() { kind::of(name.trim_end_matches('/')).to_owned() } else { row.icon.clone() };
    TabRow {
        text: named.unwrap_or(name).to_owned(),
        folder: if named.is_some() { String::new() } else { folder.to_owned() },
        leaf: named.is_some(),
        icon,
        ..row
    }
}

/// 樹裡的資料夾列
pub(super) fn folder(row: TabRow, name: impl Into<String>, open: bool) -> TabRow {
    TabRow { text: name.into(), icon: FOLDER.to_owned(), expanded: Some(open), ..row }
}

/// 可以收合的區塊標題，數量接在名稱後面
pub(super) fn section(id: String, text: impl Into<String>, count: usize, open: bool) -> TabRow {
    TabRow { id, text: text.into(), detail: count.to_string(), expanded: Some(open), strong: true, ..TabRow::default() }
}
