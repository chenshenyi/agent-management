//! plugin 目錄的查詢：tag（使用者改過的蓋掉預設）、篩選與搜尋、行數。視窗的 Plugins 頁與 `plugin` 命令共用。

mod catalog;
pub mod external;

use std::collections::{BTreeMap, BTreeSet};

pub use catalog::{PLUGINS, Plugin};

// `LINES`：照 `PLUGINS` 的順序，每個 plugin 的行數
include!(concat!(env!("OUT_DIR"), "/plugin_lines.rs"));

/// 使用者改過的 tag：plugin id → tag
pub type Tags = BTreeMap<String, Vec<String>>;

#[derive(Debug, Clone)]
pub struct Entry {
    pub plugin: &'static Plugin,
    /// 原始碼行數（不含空行與註解行）
    pub lines: u32,
    pub tags: Vec<String>,
}

/// 可以移除（停用）的；其他的拿掉就不能用了：Workspaces、背景執行、開啟方式、檔案檢視
const FIXED: [&str; 4] = ["workspaces", "agent", "open-with", "viewer"];

pub fn removable(id: &str) -> bool {
    exists(id) && !FIXED.contains(&id)
}

pub fn exists(id: &str) -> bool {
    PLUGINS.iter().any(|one| one.id == id)
}

/// 全部 plugin，照目錄的順序
pub fn entries(tags: &Tags) -> Vec<Entry> {
    PLUGINS
        .iter()
        .zip(LINES)
        .map(|(plugin, lines)| {
            let tags =
                tags.get(plugin.id).cloned().unwrap_or_else(|| plugin.tags.iter().map(|&one| one.to_owned()).collect());
            Entry { plugin, lines, tags }
        })
        .collect()
}

/// 有 `tag`（空的不限）、而且 id、名稱、說明或 tag 含 `query`（不分大小寫）的
pub fn filtered(tags: &Tags, tag: &str, query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    entries(tags)
        .into_iter()
        .filter(|entry| {
            let plugin = entry.plugin;
            matches(&[plugin.id, plugin.title, plugin.description], &entry.tags, tag, &query)
        })
        .collect()
}

/// 有 `tag`（空的不限），而且 `texts` 或 tag 含 `query`（已轉小寫）
pub fn matches(texts: &[&str], tags: &[String], tag: &str, query: &str) -> bool {
    (tag.is_empty() || tags.iter().any(|one| one == tag))
        && texts.iter().copied().chain(tags.iter().map(String::as_str)).any(|text| text.to_lowercase().contains(query))
}

/// 用得到的全部 tag，排序過
pub fn all_tags(tags: &Tags) -> BTreeSet<String> {
    entries(tags).into_iter().flat_map(|entry| entry.tags).collect()
}

/// 使用者打的一串 tag（逗號或頓號分隔）拆開，去掉空白與重複
pub fn parse_tags(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for tag in text.split([',', '，', '、']).map(str::trim).filter(|one| !one.is_empty()) {
        if !found.iter().any(|one| one == tag) {
            found.push(tag.to_owned());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{PLUGINS, Tags, all_tags, entries, filtered, parse_tags};

    #[test]
    fn only_optional_features_can_be_removed() {
        assert!(super::removable("todo") && !super::removable("agent") && !super::removable("nope"));
        assert!(super::FIXED.iter().all(|id| super::exists(id)));
    }

    #[test]
    fn ids_are_unique_and_every_plugin_has_code() {
        let ids: BTreeSet<&str> = PLUGINS.iter().map(|one| one.id).collect();
        assert_eq!(ids.len(), PLUGINS.len());
        for entry in entries(&Tags::new()) {
            assert!(entry.lines > 0 && !entry.tags.is_empty(), "{}", entry.plugin.id);
        }
    }

    #[test]
    fn user_tags_replace_the_defaults_and_can_be_filtered() {
        let tags = Tags::from([("todo".to_owned(), parse_tags("常用，常用、 我的 ,"))]);
        let ids = |tag: &str, query: &str| -> Vec<&str> {
            filtered(&tags, tag, query).iter().map(|entry| entry.plugin.id).collect()
        };
        assert_eq!(ids("我的", ""), ["todo"]);
        assert_eq!(ids("", "常用"), ["todo"]);
        assert_eq!(ids("連網", "PULL"), ["mr"]);
        assert!(!ids("規劃", "").contains(&"todo"), "預設的 tag 被取代");
        assert!(all_tags(&tags).contains("常用"));
        assert_eq!(parse_tags(" "), Vec::<String>::new());
    }
}
