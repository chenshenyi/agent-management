//! 主題：一份 TOML，深色與淺色各一組「語意名稱 → 顏色」。預設主題編在程式裡，別人的主題是不執行任何東西的資料 plugin。
//! 沒寫的名稱用預設主題的；不認得的名稱、寫不對的顏色、太大的檔案都擋下來。

use std::collections::BTreeMap;
use std::sync::OnceLock;

pub mod contrast;

use am_core::locale::tr;
use am_core::trf;
use serde::Deserialize;

/// 預設主題
pub const DEFAULT: &str = include_str!("../default.toml");

/// 主題檔最大多少
const MAX_BYTES: usize = 16 * 1024;

/// 全部可以換的顏色名稱；`ui/theme.slint` 的 `Colors` 與這裡一一對應（程式裡有測試）
pub const TOKENS: [&str; 50] = [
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
    "selection",
    "selection-text",
    "accent-muted",
    "link",
    "focus",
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
    let digits = text.strip_prefix('#').ok_or_else(|| trf!("Write colors as #rrggbb: {text}", text))?;
    let nibble = |letter: char| letter.to_digit(16).and_then(|one| u8::try_from(one).ok());
    let values: Option<Vec<u8>> = digits.chars().map(nibble).collect();
    let values = values.ok_or_else(|| trf!("Write colors as #rrggbb: {text}", text))?;
    let byte = |high: u8, low: u8| high.saturating_mul(16).saturating_add(low);
    let found = match values.as_slice() {
        [r, g, b] => Some([r.saturating_mul(17), g.saturating_mul(17), b.saturating_mul(17), 255]),
        [r1, r2, g1, g2, b1, b2] => Some([byte(*r1, *r2), byte(*g1, *g2), byte(*b1, *b2), 255]),
        [r1, r2, g1, g2, b1, b2, a1, a2] => Some([byte(*r1, *r2), byte(*g1, *g2), byte(*b1, *b2), byte(*a1, *a2)]),
        _ => None,
    };
    found.ok_or_else(|| trf!("Write colors as #rrggbb: {text}", text))
}

fn colors(table: &BTreeMap<String, String>, mode: &str) -> Result<BTreeMap<String, Rgba>, String> {
    let mut found = BTreeMap::new();
    for (name, text) in table {
        if !TOKENS.contains(&name.as_str()) {
            return Err(trf!("[{mode}] no such color name: {name}", mode, name));
        }
        found.insert(
            name.clone(),
            parse_color(text).map_err(|problem| trf!("[{mode}] {name}: {problem}", mode, name, problem))?,
        );
    }
    Ok(found)
}

/// 重點色分三級：主要動作（`accent`、`on-accent`）最強，選取（`selection`、`selection-text`）次之，
/// 輔助（`accent-muted` 圖示、`link`、`focus` 外框）最輕。主題沒寫這幾個、但寫了自己的 `accent` 時，
/// 照自己的 `accent` 推出來（`selection-text` 照自己的 `text`），不會混進預設主題的藍
fn derived(name: &str, accent: Rgba, soft: Option<Rgba>) -> Option<Rgba> {
    let with_alpha = |alpha: u8| [accent[0], accent[1], accent[2], alpha];
    match name {
        "selection" => Some(soft.unwrap_or_else(|| with_alpha(0x33))),
        "link" | "focus" => Some(accent),
        "accent-muted" => Some(with_alpha(0xb0)),
        _ => None,
    }
}

impl Theme {
    /// # Errors
    ///
    /// 太大、不是合法的 TOML、有不認得的顏色名稱或寫不對的顏色。
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err(tr("The theme file is too large").to_owned());
        }
        let file: File =
            toml::from_str(text).map_err(|error| trf!("Could not understand the theme file: {error}", error))?;
        if file.name.trim().is_empty() || file.name.chars().count() > 40 {
            return Err(tr("A theme needs a name (40 characters or fewer)").to_owned());
        }
        Ok(Self { name: file.name, dark: colors(&file.dark, "dark")?, light: colors(&file.light, "light")? })
    }

    /// 預設主題；編在程式裡，有測試保證讀得進來
    #[must_use]
    pub fn builtin() -> Self {
        static PARSED: OnceLock<Theme> = OnceLock::new();
        PARSED.get_or_init(|| Self::parse(DEFAULT).unwrap_or_default()).clone()
    }

    /// 沒寫的名稱用 `base`（預設主題）的
    #[must_use]
    pub fn over(&self, base: &Self) -> Self {
        let fill = |mine: &BTreeMap<String, Rgba>, theirs: &BTreeMap<String, Rgba>| {
            let mut all = theirs.clone();
            if let Some(accent) = mine.get("accent") {
                for name in TOKENS {
                    if let Some(found) = derived(name, *accent, mine.get("accent-soft").copied()) {
                        all.insert(name.to_owned(), found);
                    }
                }
            }
            if let Some(text) = mine.get("text") {
                all.insert("selection-text".to_owned(), *text);
            }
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
    fn a_theme_with_its_own_accent_derives_the_lighter_tiers_from_it() {
        let rose = Theme::parse("name = \"r\"\n[dark]\naccent = \"#ff3366\"\naccent-soft = \"#ff336633\"").unwrap();
        let full = rose.over(&Theme::builtin());
        assert_eq!(full.dark["selection"], [255, 0x33, 0x66, 0x33]);
        assert_eq!(full.dark["link"], [255, 0x33, 0x66, 255]);
        assert_eq!(full.dark["focus"], full.dark["link"]);
        assert_eq!(full.light["link"], Theme::builtin().light["link"], "the light side did not set an accent");
        let explicit = Theme::parse("name = \"r\"\n[dark]\naccent = \"#ff3366\"\nlink = \"#00ff00\"").unwrap();
        assert_eq!(explicit.over(&Theme::builtin()).dark["link"], [0, 255, 0, 255]);
    }

    #[test]
    fn size_and_name_limits_are_exact() {
        let padded = |size: usize| {
            let head = "name = \"x\"\n#";
            format!("{head}{}", "a".repeat(size - head.len()))
        };
        assert!(Theme::parse(&padded(16 * 1024)).is_ok());
        assert!(Theme::parse(&padded(16 * 1024 + 1)).unwrap_err().contains("too large"));
        assert!(Theme::parse(&format!("name = \"{}\"", "名".repeat(40))).is_ok());
        assert!(Theme::parse(&format!("name = \"{}\"", "名".repeat(41))).is_err());
    }

    #[test]
    fn the_muted_accent_is_derived_too() {
        let rose = Theme::parse("name = \"r\"\n[dark]\naccent = \"#ff3366\"").unwrap().over(&Theme::builtin());
        assert_eq!(rose.dark["accent-muted"], [255, 0x33, 0x66, 0xb0]);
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
            ("name = \"x\"\n[dark]\nnope = \"#000000\"", "no such color name"),
            ("name = \"x\"\n[dark]\nwindow = \"red\"", "#rrggbb"),
            ("[dark]", "understand"),
            ("name = \"\"", "name"),
            ("name = \"x\"\nextra = 1", "understand"),
        ] {
            assert!(Theme::parse(text).unwrap_err().contains(reason), "{text}");
        }
        assert!(Theme::parse(&"#".repeat(20_000)).unwrap_err().contains("too large"));
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::{Theme, parse_color};
    use crate::contrast::ratio;

    proptest! {
        #[test]
        fn theme_files_are_untrusted_input(text in "(?s).{0,600}") {
            drop(Theme::parse(&text));
            drop(parse_color(&text));
        }

        #[test]
        fn a_color_survives_being_written_and_read(red: u8, green: u8, blue: u8, alpha: u8) {
            let text = format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}");
            prop_assert_eq!(parse_color(&text), Ok([red, green, blue, alpha]));
        }

        #[test]
        fn contrast_is_symmetric_and_at_least_one(first: [u8; 4], second: [u8; 4]) {
            let (a, b) = (ratio(first, second), ratio(second, first));
            prop_assert!((a - b).abs() < 1e-9);
            prop_assert!((1.0..=21.0 + 1e-9).contains(&a));
        }
    }
}
