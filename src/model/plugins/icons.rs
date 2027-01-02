//! 每個功能自己的圖示（`ui/icons` 裡的檔名）：分頁、設定頁的 extension 清單都用這一份，一個圖示只給一個功能。

/// 功能 → 圖示
const ICONS: &[(&str, &str)] = &[
    ("agent", "bot"),
    ("open-with", "app-window"),
    ("claude-code", "claude"),
    ("past", "clock"),
    ("completion", "slash"),
    ("markdown", "text"),
    ("markdown-preview", "book"),
    ("text-edit", "square-pen"),
    ("csv", "table"),
    ("database", "database"),
    ("highlight", "code"),
    ("turns", "pages-turn"),
    ("theme", "palette"),
    ("locale", "languages"),
    ("quote", "quote"),
    ("pick", "pointer"),
    ("viewer", "file-search"),
    ("files", "folder"),
    ("context", "gauge"),
    ("goal", "target"),
    ("aside", "aside"),
    ("branch", "split"),
    ("export", "download"),
    ("tasks", "activity"),
    ("allowed", "shield-check"),
    ("search", "search"),
    ("git", "git"),
    ("blame", "user-search"),
    ("commit-trace", "link"),
    ("jj", "bird"),
    ("ai-commit", "wand"),
    ("snapshots", "camera"),
    ("todo", "todo"),
    ("jump", "compass"),
    ("chats", "chat-search"),
    ("comments", "comment-plus"),
    ("ai-review", "scan-eye"),
    ("review", "comment-check"),
    ("quick", "bolt"),
    ("heavy", "queue"),
    ("cleanup", "broom"),
    ("memory", "memory"),
    ("webview", "globe"),
    ("terminal", "terminal"),
    ("safari-cookies", "cookie"),
    ("approval", "approval"),
    ("acceptance", "badge-check"),
    ("ios-simulator", "phone"),
    ("android-emulator", "phone-play"),
    ("github", "github"),
    ("gitlab", "gitlab"),
    ("mr", "pull-request"),
    ("issue", "issue"),
    ("pipeline", "pipeline"),
    ("milestone", "milestone"),
    ("release", "release"),
    ("tag", "tag"),
    ("inbox", "bell"),
    ("attention", "hourglass"),
    ("notify", "bell-ring"),
    ("usage", "chart"),
    ("workspaces", "folders"),
    ("worktree-clean", "branch-x"),
    ("folder-tree", "folder-tree"),
    // 一個 extension 有好幾個分頁時，其他的分頁
    ("compare", "compare"),
    ("branches", "branch"),
    ("stashes", "stash"),
    ("history", "history"),
    ("devices", "device"),
    // 本程式的市集裡、還沒在 `plugin.json` 寫 `icon` 的版本
    ("awake", "moon"),
    ("bookmarks", "bookmark"),
    ("branch-age", "calendar"),
    ("coffee", "coffee"),
    ("http-client", "send"),
    ("jira", "kanban"),
    ("system", "cpu"),
    ("tracking", "arrow-up-down"),
];

/// 沒有指定圖示的外部 plugin
const PLAIN: &str = "plugin";

fn known(id: &str) -> Option<&'static str> {
    ICONS.iter().find(|(feature, _)| *feature == id).map(|(_, icon)| *icon)
}

/// 內建的功能與分頁；沒有的是拼圖
pub fn icon(id: &str) -> &'static str {
    known(id).unwrap_or(PLAIN)
}

/// 市集來的：`plugin.json` 寫的、本程式市集裡認得的，再不然照它在哪一頁（主題、語系、語言各用那一類的）
pub fn external<'name>(declared: &'name str, name: &str, page: &str) -> &'name str {
    if !declared.is_empty() {
        return declared;
    }
    known(name).unwrap_or_else(|| icon(page))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;

    use super::{ICONS, external, known};
    use crate::model::panel::groups::USUAL;
    use crate::model::plugins::PLUGINS;

    #[test]
    fn every_feature_has_an_icon_of_its_own() {
        let features = PLUGINS.iter().map(|one| one.id).chain(USUAL.iter().flat_map(|tab| tab.iter().copied()));
        let missing: Vec<_> = features.filter(|id| known(id).is_none()).collect();
        assert!(missing.is_empty(), "no icon for {missing:?}");

        let mut used: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (feature, icon) in ICONS {
            used.entry(icon).or_default().push(feature);
        }
        used.retain(|_, sharing| sharing.len() > 1);
        assert!(used.is_empty(), "shared icons: {used:?}");
    }

    #[test]
    fn every_icon_is_a_file_the_window_can_draw() {
        let listed = fs::read_to_string("ui/controls/popup/entry.slint").unwrap();
        for (feature, icon) in ICONS {
            assert!(fs::exists(format!("ui/icons/{icon}.svg")).unwrap(), "{feature}: no {icon}.svg");
            assert!(listed.contains(&format!("name == \"{icon}\"")), "{feature}: {icon} is not in Icons.of");
        }
    }

    #[test]
    fn the_pages_of_the_settings_do_not_share_icons() {
        let source = fs::read_to_string("ui/pages/settings/nav.slint").unwrap();
        let mut found: Vec<_> = source.split("icons/").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        found.retain(|one| *one != "close.svg");
        let count = found.len();
        found.sort_unstable();
        found.dedup();
        assert!(count > 20 && found.len() == count, "{found:?}");
    }

    #[test]
    fn an_extension_picks_its_icon_or_gets_one_for_its_kind() {
        assert_eq!(external("cookie", "jira", "core"), "cookie");
        assert_eq!(external("", "jira", "core"), "kanban");
        assert_eq!(external("", "theme-nord", "theme"), "palette");
        assert_eq!(external("", "mine", "core"), "plugin");
    }
}
