//! 主題：一份 TOML，深色與淺色各一組「語意名稱 → 顏色」。預設主題編在程式裡，別人的主題是不執行任何東西的資料 plugin。
//! 沒寫的名稱用預設主題的；不認得的名稱、寫不對的顏色、太大的檔案都擋下來。

use std::collections::BTreeMap;

use serde::Deserialize;

/// 預設主題
pub const DEFAULT: &str = include_str!("../default.toml");

/// 主題檔最大多少
const MAX_BYTES: usize = 16 * 1024;

/// 全部可以換的顏色名稱；`ui/theme.slint` 的 `Colors` 與這裡一一對應（程式裡有測試）
pub const TOKENS: [&str; 45] = [
    "window",
    "sidebar",
    "card",
    "card-hover",
    "guide",
    "control",
    "control-hover",
    "field",
    "border",
    "text",
    "secondary",
    "tertiary",
    "input",
    "input-border",
    "placeholder",
    "switch-off",
    "brand",
    "card-shadow",
    "syntax-keyword",
    "syntax-text",
    "syntax-comment",
    "syntax-number",
    "syntax-type",
    "syntax-function",
    "inline-code",
    "accent",
    "accent-soft",
    "on-accent",
    "warning",
    "warning-soft",
    "danger",
    "danger-soft",
    "success",
    "success-soft",
    "scrim",
    "popup-shadow",
    "git-modified",
    "git-added",
    "git-untracked",
    "git-deleted",
    "git-renamed",
    "git-conflict",
    "diff-added",
    "diff-removed",
    "match-background",
];

/// 紅、綠、藍、透明度
pub type Rgba = [u8; 4];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub dark: BTreeMap<String, Rgba>,
    pub light: BTreeMap<String, Rgba>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    #[serde(default)]
    dark: BTreeMap<String, String>,
    #[serde(default)]
    light: BTreeMap<String, String>,
}

/// `#rgb`、`#rrggbb`、`#rrggbbaa`
///
/// # Errors
///
/// 不是這幾種寫法。
pub fn parse_color(text: &str) -> Result<Rgba, String> {
    let digits = text.strip_prefix('#').ok_or_else(|| format!("顏色要寫成 #rrggbb：{text}"))?;
    let nibble = |letter: char| letter.to_digit(16).and_then(|one| u8::try_from(one).ok());
    let values: Option<Vec<u8>> = digits.chars().map(nibble).collect();
    let values = values.ok_or_else(|| format!("顏色要寫成 #rrggbb：{text}"))?;
    let byte = |high: u8, low: u8| high.saturating_mul(16).saturating_add(low);
    let found = match values.as_slice() {
        [r, g, b] => Some([r.saturating_mul(17), g.saturating_mul(17), b.saturating_mul(17), 255]),
        [r1, r2, g1, g2, b1, b2] => Some([byte(*r1, *r2), byte(*g1, *g2), byte(*b1, *b2), 255]),
        [r1, r2, g1, g2, b1, b2, a1, a2] => Some([byte(*r1, *r2), byte(*g1, *g2), byte(*b1, *b2), byte(*a1, *a2)]),
        _ => None,
    };
    found.ok_or_else(|| format!("顏色要寫成 #rrggbb：{text}"))
}

fn colors(table: &BTreeMap<String, String>, mode: &str) -> Result<BTreeMap<String, Rgba>, String> {
    let mut found = BTreeMap::new();
    for (name, text) in table {
        if !TOKENS.contains(&name.as_str()) {
            return Err(format!("[{mode}] 沒有這個顏色名稱：{name}"));
        }
        found.insert(name.clone(), parse_color(text).map_err(|problem| format!("[{mode}] {name}：{problem}"))?);
    }
    Ok(found)
}

impl Theme {
    /// # Errors
    ///
    /// 太大、不是合法的 TOML、有不認得的顏色名稱或寫不對的顏色。
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("主題檔太大".to_owned());
        }
        let file: File = toml::from_str(text).map_err(|error| format!("主題檔看不懂：{error}"))?;
        if file.name.trim().is_empty() || file.name.chars().count() > 40 {
            return Err("主題要有名稱（40 字以內）".to_owned());
        }
        Ok(Self { name: file.name, dark: colors(&file.dark, "dark")?, light: colors(&file.light, "light")? })
    }

    /// 預設主題；編在程式裡，有測試保證讀得進來
    #[must_use]
    pub fn builtin() -> Self {
        Self::parse(DEFAULT).unwrap_or_default()
    }

    /// 沒寫的名稱用 `base`（預設主題）的
    #[must_use]
    pub fn over(&self, base: &Self) -> Self {
        let fill = |mine: &BTreeMap<String, Rgba>, theirs: &BTreeMap<String, Rgba>| {
            let mut all = theirs.clone();
            all.extend(mine.iter().map(|(name, color)| (name.clone(), *color)));
            all
        };
        Self { name: self.name.clone(), dark: fill(&self.dark, &base.dark), light: fill(&self.light, &base.light) }
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT, TOKENS, Theme, parse_color};

    #[test]
    fn the_default_theme_covers_every_name_in_both_modes() {
        let theme = Theme::parse(DEFAULT).unwrap();
        for name in TOKENS {
            assert!(theme.dark.contains_key(name) && theme.light.contains_key(name), "{name}");
        }
        assert_eq!((theme.dark.len(), theme.light.len()), (TOKENS.len(), TOKENS.len()));
    }

    #[test]
    fn colors_come_in_three_shapes_and_nothing_else() {
        assert_eq!(parse_color("#fff"), Ok([255, 255, 255, 255]));
        assert_eq!(parse_color("#1c1c1e"), Ok([0x1c, 0x1c, 0x1e, 255]));
        assert_eq!(parse_color("#0a84ff33"), Ok([0x0a, 0x84, 0xff, 0x33]));
        for bad in ["red", "#12", "#gggggg", "#1234567", "", "rgb(1,2,3)"] {
            assert!(parse_color(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_theme_file_is_checked_and_missing_names_fall_back() {
        let mine = Theme::parse("name = \"x\"\n[dark]\nwindow = \"#000000\"").unwrap();
        let full = mine.over(&Theme::builtin());
        assert_eq!(full.dark["window"], [0, 0, 0, 255]);
        assert_eq!(full.dark["text"], Theme::builtin().dark["text"]);
        assert_eq!(full.light["window"], Theme::builtin().light["window"]);
        for (text, reason) in [
            ("name = \"x\"\n[dark]\nnope = \"#000000\"", "沒有這個顏色名稱"),
            ("name = \"x\"\n[dark]\nwindow = \"red\"", "顏色要寫成"),
            ("[dark]", "看不懂"),
            ("name = \"\"", "名稱"),
            ("name = \"x\"\nextra = 1", "看不懂"),
        ] {
            assert!(Theme::parse(text).unwrap_err().contains(reason), "{text}");
        }
        assert!(Theme::parse(&"#".repeat(20_000)).unwrap_err().contains("太大"));
    }
}
