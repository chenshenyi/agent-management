//! 視窗版面：側欄寬度、開著的分頁、右側欄的功能怎麼疊成分頁、哪些分頁露在外面。存在 `state` 的 `window.json`。

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use serde::{Deserialize, Serialize};

use super::groups::Groups;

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
    /// 開著的分頁：使用者選的功能；`None` 是還沒選過
    pub external_tab: Option<String>,
    /// 右側欄的分頁（第一個功能的名稱）要不要露在外面（`false` 是收進「⋯」）；只記使用者改過的
    pub tabs: BTreeMap<String, bool>,
    /// 右側欄的每個分頁由上到下是哪些功能，包括停用的；空的照預設
    pub groups: Groups,
    /// 疊在一起的功能展開著沒有；只記使用者改過的
    pub open: BTreeMap<String, bool>,
    /// 疊在一起的功能各佔多少高度，只看彼此的比例；只記使用者拖過的
    pub weights: BTreeMap<String, u16>,
    /// 以前一個功能一個分頁時的順序：只讀，讀到就換成 `groups`
    #[serde(skip_serializing)]
    pub tab_order: Vec<String>,
    pub display: Display,
    /// 中間欄長行自動折行
    pub wrap_lines: bool,
    /// 排隊中的訊息收成一行
    pub queue_collapsed: bool,
}

/// 以前一家一個分頁，現在都在 MR 分頁
const FORMER: [&str; 2] = ["github", "gitlab"];
const REQUESTS: &str = "mr";

impl Layout {
    /// 舊版存下的分頁名稱換成現在的，使用者擺的位置與露不露出來照舊
    #[must_use]
    pub fn current(mut self) -> Self {
        if self.external_tab.as_deref().is_some_and(|one| FORMER.contains(&one)) {
            self.external_tab = Some(REQUESTS.to_owned());
        }
        let chosen: Vec<bool> = FORMER.iter().filter_map(|one| self.tabs.remove(*one)).collect();
        // 只收起其中一家的，另一家還露在外面
        if chosen.len() == FORMER.len() && !chosen.contains(&true) {
            self.tabs.entry(REQUESTS.to_owned()).or_insert(false);
        }
        if let Some(first) = self.tab_order.iter_mut().find(|one| FORMER.contains(&one.as_str())) {
            REQUESTS.clone_into(first);
        }
        let mut seen = BTreeSet::new();
        self.tab_order.retain(|one| !FORMER.contains(&one.as_str()) && seen.insert(one.clone()));
        let order = mem::take(&mut self.tab_order);
        if self.groups.is_empty() {
            self.groups = order.into_iter().map(|one| vec![one]).collect();
        }
        self
    }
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
            groups: Groups::new(),
            open: BTreeMap::new(),
            weights: BTreeMap::new(),
            tab_order: Vec::new(),
            display: Display::default(),
            wrap_lines: true,
            queue_collapsed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn a_layout_saved_with_a_tab_for_each_site_keeps_its_places() {
        let names = |list: &str| list.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let saved = |hidden: &[&str]| {
            Layout {
                external_tab: Some("gitlab".to_owned()),
                tabs: hidden.iter().map(|one| ((*one).to_owned(), false)).collect(),
                tab_order: names("todo gitlab files github git"),
                ..Layout::default()
            }
            .current()
        };
        let found = saved(&["github"]);
        let alone = |list: &str| names(list).into_iter().map(|one| vec![one]).collect::<Vec<_>>();
        assert_eq!((found.external_tab.as_deref(), found.groups), (Some("mr"), alone("todo mr files git")));
        assert_eq!(found.tab_order, Vec::<String>::new());
        assert!(found.tabs.is_empty());
        assert_eq!(saved(&["github", "gitlab"]).tabs.get("mr"), Some(&false));
        assert_eq!(Layout::default().current(), Layout::default());
    }
}
