//! 右側欄的分頁：文件（含檔案操作）、搜尋、Git（改動與歷史）。待辦與改動快照是內建的分頁 plugin（`gui/addons/`），走通用分頁。

pub mod changes;
pub mod files;
pub mod history;
pub mod ops;
pub mod search;
