//! 顏色名稱的清單，與「沒寫時從哪個名稱推出來」的規則。

use crate::Rgba;

/// 全部可以換的顏色名稱；`ui/theme.slint` 的 `Colors` 與這裡一一對應（程式裡有測試）
pub const TOKENS: [&str; 101] = [
    // 底色
    "window",
    "titlebar",
    "sidebar",
    "inspector",
    "statusbar",
    "card",
    "card-hover",
    "message",
    "popup",
    "code-background",
    "field",
    "input",
    "hover",
    // 線與陰影
    "border",
    "separator",
    "popup-border",
    "input-border",
    "guide",
    "scrim",
    "card-shadow",
    "popup-shadow",
    // 文字
    "text",
    "secondary",
    "tertiary",
    "placeholder",
    "disabled",
    "link",
    "heading",
    "quote-text",
    "quote-bar",
    "table-border",
    "inline-code",
    // 按鈕與控制項
    "control",
    "control-hover",
    "button",
    "button-hover",
    "button-text",
    "checkbox",
    "progress",
    "progress-track",
    "badge",
    // 重點色與選取
    "accent",
    "accent-hover",
    "accent-soft",
    "accent-muted",
    "on-accent",
    "focus",
    "selection",
    "selection-text",
    "tab-selected",
    "tab-selected-text",
    "text-selection",
    "tree-highlight",
    "drop-target",
    // 圖示
    "icon",
    "icon-folder",
    "icon-file",
    "icon-repository",
    "icon-worktree",
    "brand",
    // 狀態
    "warning",
    "danger",
    "danger-soft",
    "success",
    "state-running",
    "state-attention",
    "state-done",
    "state-idle",
    "mr-open",
    "mr-draft",
    "mr-merged",
    "mr-closed",
    // git 與 diff
    "git-modified",
    "git-added",
    "git-untracked",
    "git-deleted",
    "git-renamed",
    "git-conflict",
    "diff-added",
    "diff-removed",
    "diff-header",
    "line-number",
    "line-highlight",
    "match-background",
    "comment-range",
    // 語法上色
    "syntax-keyword",
    "syntax-text",
    "syntax-comment",
    "syntax-number",
    "syntax-boolean",
    "syntax-type",
    "syntax-namespace",
    "syntax-function",
    "syntax-macro",
    "syntax-attribute",
    "syntax-key",
    "syntax-link",
    "syntax-tag",
    "syntax-heading",
    "syntax-operator",
    "syntax-reference",
];

/// 以前有、畫面已經不用的名稱：舊的主題檔寫了照樣能裝，只是沒有作用
pub const RETIRED: [&str; 3] = ["switch-off", "warning-soft", "success-soft"];

/// 從上一層的顏色怎麼得到這一個
#[derive(Clone, Copy)]
pub enum Change {
    Same,
    /// 換成這個透明度
    Alpha(u8),
    Darker,
}

impl Change {
    pub fn apply(self, color: Rgba) -> Rgba {
        let [red, green, blue, alpha] = color;
        let darker = |value: u8| value.saturating_sub(value.div_euclid(7));
        match self {
            Self::Same => color,
            Self::Alpha(wanted) => [red, green, blue, wanted],
            Self::Darker => [darker(red), darker(green), darker(blue), alpha],
        }
    }
}

/// （名稱, 上一層, 怎麼變）：主題沒寫某個名稱、但寫了它的上一層時，從上一層推出來，不會混進預設主題的顏色。
/// 只寫十幾個顏色的主題因此也完整；要更細再一個一個寫。照順序推，上一層要排在前面；同一個名稱有兩行時先中的算
pub const DERIVED: [(&str, &str, Change); 60] = [
    ("selection", "accent-soft", Change::Same),
    ("selection", "accent", Change::Alpha(0x33)),
    ("selection-text", "text", Change::Same),
    ("link", "accent", Change::Same),
    ("focus", "accent", Change::Same),
    ("accent-muted", "accent", Change::Alpha(0xb0)),
    ("accent-hover", "accent", Change::Darker),
    ("titlebar", "window", Change::Same),
    ("statusbar", "sidebar", Change::Same),
    ("inspector", "sidebar", Change::Same),
    ("popup", "card", Change::Same),
    ("message", "card", Change::Same),
    ("popup-border", "border", Change::Same),
    ("separator", "border", Change::Same),
    ("code-background", "field", Change::Same),
    ("hover", "control", Change::Same),
    ("button", "control", Change::Same),
    ("button-hover", "control-hover", Change::Same),
    ("button-text", "text", Change::Same),
    ("disabled", "tertiary", Change::Same),
    ("tab-selected", "selection", Change::Same),
    ("tab-selected-text", "selection-text", Change::Same),
    ("tree-highlight", "accent", Change::Same),
    ("drop-target", "accent", Change::Alpha(0x47)),
    ("text-selection", "accent", Change::Alpha(0x66)),
    ("comment-range", "accent", Change::Alpha(0x2e)),
    ("badge", "danger", Change::Same),
    ("checkbox", "accent", Change::Same),
    ("progress", "accent", Change::Same),
    ("progress-track", "control", Change::Same),
    ("icon", "secondary", Change::Same),
    ("icon-folder", "secondary", Change::Same),
    ("icon-file", "tertiary", Change::Same),
    ("icon-repository", "accent-muted", Change::Same),
    ("icon-worktree", "accent-muted", Change::Same),
    ("state-running", "git-added", Change::Same),
    ("state-attention", "warning", Change::Same),
    ("state-done", "accent", Change::Same),
    ("state-idle", "tertiary", Change::Same),
    ("mr-open", "success", Change::Same),
    ("mr-draft", "secondary", Change::Same),
    ("mr-merged", "accent", Change::Same),
    ("mr-closed", "danger", Change::Same),
    ("heading", "text", Change::Same),
    ("quote-bar", "border", Change::Same),
    ("quote-text", "secondary", Change::Same),
    ("table-border", "border", Change::Same),
    ("line-number", "tertiary", Change::Same),
    ("line-highlight", "match-background", Change::Same),
    ("diff-header", "control", Change::Same),
    ("syntax-boolean", "syntax-number", Change::Same),
    ("syntax-operator", "text", Change::Same),
    ("syntax-reference", "text", Change::Same),
    ("syntax-macro", "syntax-function", Change::Same),
    ("syntax-attribute", "syntax-function", Change::Same),
    ("syntax-key", "syntax-function", Change::Same),
    ("syntax-link", "syntax-function", Change::Same),
    ("syntax-tag", "syntax-keyword", Change::Same),
    ("syntax-heading", "syntax-keyword", Change::Same),
    ("syntax-namespace", "syntax-type", Change::Same),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{DERIVED, RETIRED, TOKENS};
    use crate::Theme;

    #[test]
    fn every_rule_names_known_colors_and_parents_come_first() {
        for (at, (name, parent, _)) in DERIVED.iter().enumerate() {
            assert!(TOKENS.contains(name) && TOKENS.contains(parent), "{name} <- {parent}");
            assert!(!DERIVED[at..].iter().any(|(later, ..)| later == parent), "{parent} is derived after {name}");
        }
        assert_eq!(TOKENS.iter().collect::<BTreeSet<_>>().len(), TOKENS.len());
    }

    #[test]
    fn a_theme_that_names_only_the_base_colors_shows_none_of_the_default_ones() {
        let derived: BTreeSet<_> = DERIVED.iter().map(|(name, ..)| *name).collect();
        let base = TOKENS.iter().filter(|name| !derived.contains(*name));
        let lines: Vec<_> = base.map(|name| format!("{name} = \"#123456\"")).collect();
        let lines = lines.join("\n");
        let full = Theme::parse(&format!("name = \"x\"\n[dark]\n{lines}")).unwrap().over(&Theme::builtin());
        for name in TOKENS.into_iter().filter(|name| *name != "accent-hover") {
            assert_eq!(full.dark[name][..3], [0x12, 0x34, 0x56], "{name}");
        }
        assert_eq!(full.dark["accent-hover"], [0x10, 0x2d, 0x4a, 255], "a little darker than the accent");
    }

    #[test]
    fn names_that_are_no_longer_used_are_accepted_and_ignored() {
        for name in RETIRED {
            let theme = Theme::parse(&format!("name = \"x\"\n[dark]\n{name} = \"#123456\"")).unwrap();
            assert!(theme.dark.is_empty() && !TOKENS.contains(&name), "{name}");
        }
    }
}
