//! 視窗版面：側欄寬度、開著的分頁、哪些分頁露在外面與它們的先後。存在 `state` 的 `window.json`。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 側欄卡片顯示哪些資訊。MR 要呼叫 `gh` 連網，所以預設關
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub branch: bool,
    pub agent: bool,
    pub mr: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self { branch: true, agent: true, mr: false }
    }
}

/// 視窗版面與搜尋選項，下次開啟照舊（存在 state）
#[expect(clippy::struct_excessive_bools, reason = "一個開關一個欄位")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub left_open: bool,
    pub right_open: bool,
    pub left_width: u16,
    pub right_width: u16,
    /// 開著的外部分頁（plugin 名稱）；`None` 是內建分頁
    pub external_tab: Option<String>,
    /// 右側欄的分頁要不要露在外面（`false` 是收進「⋯」）；只記使用者改過的
    pub tabs: BTreeMap<String, bool>,
    /// 右側欄分頁的順序，包括當時看不到的；空的照預設
    pub tab_order: Vec<String>,
    pub display: Display,
    /// 中間欄長行自動折行
    pub wrap_lines: bool,
    /// 排隊中的訊息收成一行
    pub queue_collapsed: bool,
}

/// 左、右側欄寬度的範圍；`ui/app.slint` 的拖曳把手用同樣的數字
pub const LEFT_WIDTH: (u16, u16) = (200, 520);
pub const RIGHT_WIDTH: (u16, u16) = (304, 640);

impl Default for Layout {
    fn default() -> Self {
        Self {
            left_open: true,
            right_open: true,
            left_width: 300,
            right_width: 360,
            external_tab: None,
            tabs: BTreeMap::new(),
            tab_order: Vec::new(),
            display: Display::default(),
            wrap_lines: true,
            queue_collapsed: false,
        }
    }
}
