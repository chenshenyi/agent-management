//! 在設定頁裡找東西：分頁、設定與 plugin。每個字都要出現，不分大小寫；目前的語言與英文原文都找得到。

use std::iter;

use super::settings::{GROUPS, Kind, SETTINGS, Setting, is_global};
use am_core::locale::Msg;

/// 找到的一項：打開 `page`；`key` 不空是那一頁的一個設定，`plugin` 不空是那個 plugin 的頁面
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub page: &'static str,
    pub key: &'static str,
    pub plugin: String,
    pub title: String,
    /// 在哪裡（群組與分頁的名稱）
    pub place: String,
}

/// 可以被找到的一項與它的字
#[derive(Debug)]
pub struct Candidate {
    pub hit: Hit,
    /// 名稱以外也算的字：說明、代號、英文原文
    pub texts: Vec<String>,
}

fn both(text: Msg) -> [String; 2] {
    [text.tr().to_owned(), text.source().to_owned()]
}

/// 分頁在哪一組、叫什麼：`Agent › 背景執行`；自己就是一頁的群組只有名稱
pub fn place(page: &str) -> String {
    let found = GROUPS.iter().find_map(|group| {
        let title = group.pages.iter().find(|(id, _)| *id == page).map(|(_, title)| *title);
        title.map(|title| format!("{} › {}", group.title.tr(), title.tr()))
    });
    found.unwrap_or_else(|| GROUPS.iter().find(|one| one.id == page).map_or("", |one| one.title.tr()).to_owned())
}

fn of_page(id: &'static str, title: Msg, group: Msg) -> Candidate {
    // 沒有自己一列的設定（主題、語系）跳不過去，它的字算在分頁上
    let inside = SETTINGS.iter().filter(|one| one.section.page() == id && !one.section.has_rows()).flat_map(words);
    let texts = both(title).into_iter().chain(both(group)).chain(iter::once(id.to_owned())).chain(inside).collect();
    let hit = Hit {
        page: id,
        key: "",
        plugin: String::new(),
        title: title.tr().to_owned(),
        place: if title.source() == group.source() { String::new() } else { group.tr().to_owned() },
    };
    Candidate { hit, texts }
}

/// 一個設定的名稱、說明、代號與選項
fn words(one: &Setting) -> Vec<String> {
    let choices: &[&str] = match one.kind {
        Kind::Choice(choices) | Kind::Suggestions(choices) => choices,
        Kind::Text | Kind::List | Kind::App | Kind::Multiline => &[],
    };
    let texts = both(one.label).into_iter().chain(both(one.help)).chain(iter::once(one.key.to_owned()));
    texts.chain(choices.iter().map(|&choice| choice.to_owned())).collect()
}

fn of_setting(one: &Setting) -> Candidate {
    let page = one.section.page();
    Candidate {
        texts: words(one),
        hit: Hit { page, key: one.key, plugin: String::new(), title: one.label.tr().to_owned(), place: place(page) },
    }
}

/// 分頁與設定；`folder` 是在改某個資料夾，沒有只在全域的
fn built_in(folder: bool) -> Vec<Candidate> {
    let pages = GROUPS.iter().flat_map(|group| {
        let own = group.pages.is_empty().then(|| of_page(group.id, group.title, group.title));
        own.into_iter().chain(group.pages.iter().map(|(id, title)| of_page(id, *title, group.title)))
    });
    let mut found: Vec<Candidate> =
        pages.chain(SETTINGS.iter().filter(|one| one.section.has_rows()).map(of_setting)).collect();
    found.retain(|one| !folder || !is_global(one.hit.page));
    found
}

/// 找 `words`；`plugins` 只在全域找。名稱就對上的排前面，其他照分頁、設定、plugin 的順序
pub fn find(words: &str, folder: bool, plugins: Vec<Candidate>) -> Vec<Hit> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let holds = |text: &str, word: &String| text.to_lowercase().contains(word);
    let mut all = built_in(folder);
    if !folder {
        all.extend(plugins);
    }
    // 只有所在的分頁對上不算，否則找分頁名稱會列出它底下的每一個設定
    all.retain(|one| {
        let own = |word: &String| holds(&one.hit.title, word) || one.texts.iter().any(|text| holds(text, word));
        words.iter().any(own) && words.iter().all(|word| own(word) || holds(&one.hit.place, word))
    });
    let mut hits: Vec<Hit> = all.into_iter().map(|one| one.hit).collect();
    hits.sort_by_key(|hit| !words.iter().all(|word| holds(&hit.title, word)));
    hits
}

#[cfg(test)]
mod tests {
    use super::{Candidate, Hit, find};
    use crate::model::settings::PLUGIN_GROUP;

    fn plugin() -> Candidate {
        let hit = Hit {
            page: "core",
            key: "",
            plugin: "todo".to_owned(),
            title: "To-do".to_owned(),
            place: "Extensions › Core extensions".to_owned(),
        };
        Candidate { hit, texts: vec!["Notes the model left".to_owned()] }
    }

    fn names(words: &str, folder: bool) -> Vec<String> {
        let name =
            |hit: Hit| [hit.key, &hit.plugin, hit.page].into_iter().find(|one| !one.is_empty()).map(str::to_owned);
        find(words, folder, vec![plugin()]).into_iter().filter_map(name).collect()
    }

    #[test]
    fn finds_pages_settings_and_plugins() {
        for (words, first) in [
            ("model", "claude.model"),
            ("QUOTA", "claude.on_limit"),
            ("claude.effort", "claude.effort"),
            ("opus", "commit.model"),
            ("commit prompt", "commit.prompt"),
            ("marketplace", "market"),
            ("about", "about"),
            ("appearance.theme", "theme"),
            ("appearance.language", "locale"),
            ("to-do", "todo"),
        ] {
            assert_eq!(names(words, false).first().map(String::as_str), Some(first), "{words}");
        }
        assert!(names("  ", false).is_empty() && names("model nowhere", false).is_empty());
        // 名稱對上的在前，只有說明提到的在後
        assert_eq!(names("model", false), ["claude.model", "commit.model", "todo"]);
        // 分頁的名稱不會帶出底下每一個設定
        assert_eq!(names("imported folders", false), ["roots"]);
        assert_eq!(names("git hosting", false), ["hosting"]);
    }

    #[test]
    fn a_folder_only_finds_what_it_can_change() {
        assert_eq!(names("model", true), ["claude.model", "commit.model"]);
        assert!(names(PLUGIN_GROUP, true).is_empty() && names("theme", true).is_empty());
    }
}
