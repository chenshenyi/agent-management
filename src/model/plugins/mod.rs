//! plugin 目錄的查詢：tag（使用者改過的蓋掉預設）、篩選與搜尋、行數。視窗的 Plugins 頁與 `plugin` 命令共用。

mod catalog;

use crate::system::config::Config;
use std::collections::{BTreeMap, BTreeSet};

pub use catalog::{PLUGINS, Plugin};

// `BYTES`：照 `PLUGINS` 的順序，每個 plugin 原始碼的位元組數
include!(concat!(env!("OUT_DIR"), "/plugin_sizes.rs"));

/// 使用者改過的 tag：plugin id → tag
pub type Tags = BTreeMap<String, Vec<String>>;

#[derive(Debug, Clone)]
pub struct Entry {
    pub plugin: &'static Plugin,
    /// 原始碼大小（位元組）
    pub bytes: u64,
    pub tags: Vec<String>,
}

/// 可以移除（停用）的；其他的拿掉就不能用了：Workspaces、背景執行、開啟方式、檔案檢視
const FIXED: [&str; 4] = ["workspaces", "agent", "open-with", "viewer"];

pub fn removable(id: &str) -> bool {
    exists(id) && !FIXED.contains(&id)
}

/// 位元組數寫成 `12 KB`、`1.4 MB`
pub fn size_text(bytes: u64) -> String {
    const KILO: u64 = 1024;
    const MEGA: u64 = 1024 * 1024;
    // 只是顯示用的概略值
    let in_units = |unit: u64, decimals: usize| {
        let tenths = bytes.saturating_mul(10).checked_div(unit).unwrap_or_default();
        let whole = tenths.checked_div(10).unwrap_or_default();
        let tenth = tenths.checked_rem(10).unwrap_or_default();
        if decimals == 0 { whole.to_string() } else { format!("{whole}.{tenth}") }
    };
    match bytes {
        0..KILO => format!("{bytes} B"),
        KILO..MEGA => format!("{} KB", in_units(KILO, 0)),
        _ => format!("{} MB", in_units(MEGA, 1)),
    }
}

/// 這個 plugin 在用：自己沒被移除，它依賴的（一路往下）也都沒有
pub fn enabled(config: &Config, id: &str) -> bool {
    config.enabled(id) && requires(id).iter().all(|needed| enabled(config, needed))
}

/// 內建 plugin 依賴的其他 plugin
pub fn requires(id: &str) -> &'static [&'static str] {
    PLUGINS.iter().find(|one| one.id == id).map_or(&[], |one| one.requires)
}

pub fn exists(id: &str) -> bool {
    PLUGINS.iter().any(|one| one.id == id)
}

/// 全部 plugin，照目錄的順序
pub fn entries(tags: &Tags) -> Vec<Entry> {
    PLUGINS
        .iter()
        .zip(BYTES)
        .map(|(plugin, bytes)| {
            let tags =
                tags.get(plugin.id).cloned().unwrap_or_else(|| plugin.tags.iter().map(|&one| one.to_owned()).collect());
            Entry { plugin, bytes, tags }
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

    use super::{Config, PLUGINS, Tags, all_tags, entries, filtered, parse_tags};

    #[test]
    fn removing_a_requirement_turns_off_what_needs_it() {
        let mut config = Config::default();
        assert!(super::enabled(&config, "lang-rust"));
        config.plugins.disabled.push("highlight".to_owned());
        assert!(!super::enabled(&config, "lang-rust") && !super::enabled(&config, "highlight"));
        assert!(super::enabled(&config, "todo"));
        config.plugins.disabled = vec!["lang-rust".to_owned()];
        assert!(!super::enabled(&config, "lang-rust") && super::enabled(&config, "highlight"));
    }

    #[test]
    fn requirements_exist_and_do_not_loop() {
        for plugin in &PLUGINS {
            let mut wanted: Vec<&str> = plugin.requires.to_vec();
            let mut steps = 0;
            while let Some(one) = wanted.pop() {
                assert!(super::exists(one) && one != plugin.id, "{} → {one}", plugin.id);
                steps += 1;
                assert!(steps <= PLUGINS.len(), "{} 的依賴繞圈", plugin.id);
                wanted.extend(super::requires(one));
            }
        }
    }

    #[test]
    fn only_optional_features_can_be_removed() {
        assert!(super::removable("todo") && !super::removable("agent") && !super::removable("nope"));
        assert!(super::FIXED.iter().all(|id| super::exists(id)));
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!([0, 2048, 1_572_864].map(super::size_text), ["0 B", "2 KB", "1.5 MB"]);
    }

    #[test]
    fn ids_are_unique_and_every_plugin_has_code() {
        let ids: BTreeSet<&str> = PLUGINS.iter().map(|one| one.id).collect();
        assert_eq!(ids.len(), PLUGINS.len());
        for entry in entries(&Tags::new()) {
            assert!(entry.bytes > 0 && !entry.tags.is_empty(), "{}", entry.plugin.id);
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
