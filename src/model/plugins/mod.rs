//! plugin 目錄的查詢：tag（做 plugin 的人定的，使用者不能改）、篩選與搜尋、行數。視窗的 Plugins 頁與 `plugin` 命令共用。

mod catalog;
mod icons;
#[cfg(test)]
mod shared;

use super::settings::{SETTINGS, page_owner};
use crate::system::config::Config;
use std::collections::BTreeSet;

pub use catalog::{MOVED, PLUGINS, Plugin};
pub use icons::{external as external_icon, icon};

// `BYTES`：照 `PLUGINS` 的順序，每個 plugin 原始碼的位元組數
include!(concat!(env!("OUT_DIR"), "/plugin_sizes.rs"));

#[derive(Debug, Clone)]
pub struct Entry {
    pub plugin: &'static Plugin,
    /// 原始碼大小（位元組）
    pub bytes: u64,
    pub tags: Vec<String>,
}

/// 可以移除（停用）的；其他的拿掉就不能用了：Workspaces、背景執行、開啟方式、檔案檢視、資料夾樹
const FIXED: [&str; 5] = ["workspaces", "agent", "open-with", "viewer", "folder-tree"];

pub fn removable(id: &str) -> bool {
    exists(id) && !FIXED.contains(&id)
}

/// 位元組數寫成 `12 KB`、`1.4 MB`、`3.0 GB`
pub fn size_text(bytes: u64) -> String {
    const KILO: u64 = 1024;
    const MEGA: u64 = 1024 * 1024;
    const GIGA: u64 = 1024 * 1024 * 1024;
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
        MEGA..GIGA => format!("{} MB", in_units(MEGA, 1)),
        _ => format!("{} GB", in_units(GIGA, 1)),
    }
}

/// 這個 plugin 在用：自己沒被移除，它依賴的（一路往下）也都沒有
pub fn enabled(config: &Config, id: &str) -> bool {
    config.kept(id) && requires(id).iter().all(|needed| enabled(config, needed))
}

/// 設定頁的這個分頁有東西可改：它列的設定不是全都屬於移除掉的 plugin
pub fn page_used(config: &Config, page: &str) -> bool {
    if page_owner(page).is_some_and(|id| !enabled(config, id)) {
        return false;
    }
    let mut own = SETTINGS.iter().filter(|one| one.section.has_rows() && one.section.page() == page).peekable();
    own.peek().is_none() || own.any(|one| enabled(config, one.plugin))
}

/// 內建 plugin 依賴的其他 plugin
pub fn requires(id: &str) -> &'static [&'static str] {
    PLUGINS.iter().find(|one| one.id == id).map_or(&[], |one| one.requires)
}

pub fn exists(id: &str) -> bool {
    PLUGINS.iter().any(|one| one.id == id)
}

/// 全部 plugin，照目錄的順序
pub fn entries() -> Vec<Entry> {
    PLUGINS
        .iter()
        .zip(BYTES)
        .map(|(plugin, bytes)| {
            let tags = plugin.tags.iter().map(|one| one.tr().to_owned()).collect();
            Entry { plugin, bytes, tags }
        })
        .collect()
}

/// 有 `tag`（空的不限）、而且 id、名稱、說明或 tag 含 `query`（不分大小寫）的
pub fn filtered(tag: &str, query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    entries()
        .into_iter()
        .filter(|entry| {
            let plugin = entry.plugin;
            matches(&[plugin.id, plugin.title.tr(), plugin.description.tr()], &entry.tags, tag, &query)
        })
        .collect()
}

/// 有 `tag`（空的不限），而且 `texts` 或 tag 含 `query`（已轉小寫）
pub fn matches(texts: &[&str], tags: &[String], tag: &str, query: &str) -> bool {
    (tag.is_empty() || tags.iter().any(|one| one == tag))
        && texts.iter().copied().chain(tags.iter().map(String::as_str)).any(|text| text.to_lowercase().contains(query))
}

/// 用得到的全部 tag，排序過
pub fn all_tags() -> BTreeSet<String> {
    entries().into_iter().flat_map(|entry| entry.tags).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;

    use super::shared::CORE;
    use super::{PLUGINS, all_tags, entries, filtered};

    /// 資料夾裡全部的原始檔（不含測試），相對 repo 根目錄
    fn sources(directory: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(directory).unwrap().map(Result::unwrap) {
            let path = entry.path();
            let name = entry.file_name().into_string().unwrap();
            if path.is_dir() {
                if !["target", "tests", "layout_tests", "e2e"].contains(&name.as_str()) {
                    sources(&path, found);
                }
            } else if path.extension().is_some_and(|one| one == "rs" || one == "slint")
                && !name.ends_with("test.rs")
                && !name.ends_with("tests.rs")
            {
                found.push(path.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap().display().to_string());
            }
        }
    }

    /// 新的原始檔要嘛屬於一個 extension，要嘛明寫是共用的；不能都沒有，也不能重複
    #[test]
    fn every_source_file_belongs_somewhere() {
        let mut found = Vec::new();
        for top in ["src", "crates", "ui"] {
            sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join(top), &mut found);
        }
        let mut owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for plugin in &PLUGINS {
            for source in plugin.sources {
                owners.entry(source).or_default().push(plugin.id);
            }
        }
        let covers = |core: &str, file: &str| file == core || (core.ends_with('/') && file.starts_with(core));
        for file in &found {
            let core = CORE.iter().filter(|one| covers(one, file)).map(|_| "core");
            let all: Vec<&str> = owners.get(file.as_str()).into_iter().flatten().copied().chain(core).collect();
            assert_eq!(all.len(), 1, "{file} 登記在 {all:?}：要剛好一個（catalog.rs 或 shared.rs）");
        }
        for core in CORE {
            assert!(found.iter().any(|file| covers(core, file)), "{core} 不在了");
        }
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

    /// 市集裡的同名 extension 要裝得起來
    #[test]
    fn moved_plugins_are_no_longer_built_in() {
        assert!(super::MOVED.iter().all(|(id, _)| !super::exists(id)));
    }

    #[test]
    fn sizes_are_readable() {
        let sizes = [0, 2048, 1_572_864, 45_634_027_520].map(super::size_text);
        assert_eq!(sizes, ["0 B", "2 KB", "1.5 MB", "42.5 GB"]);
    }

    #[test]
    fn ids_are_unique_and_every_plugin_has_code() {
        let ids: BTreeSet<&str> = PLUGINS.iter().map(|one| one.id).collect();
        assert_eq!(ids.len(), PLUGINS.len());
        for entry in entries() {
            assert!(entry.bytes > 0 && !entry.tags.is_empty(), "{}", entry.plugin.id);
        }
    }

    #[test]
    fn plugins_are_found_by_tag_and_text() {
        let ids = |tag: &str, query: &str| -> Vec<&str> {
            filtered(tag, query).iter().map(|entry| entry.plugin.id).collect()
        };
        assert_eq!(ids("Network", "GLAB"), ["gitlab"]);
        assert!(ids("Network", "").contains(&"gitlab") && !ids("Network", "").contains(&"files"));
        assert!(all_tags().contains("Network"));
    }
}
