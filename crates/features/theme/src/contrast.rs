//! 主題的對比檢查：算出各組「字在底色上」的對比（WCAG 2 的算法），太低的列出來。
//! 預設主題與每個主題檔都要過；沒有畫面也能跑。

use std::collections::BTreeMap;

use crate::{Rgba, TOKENS, Theme};
use am_core::trf;

/// 一組要檢查的搭配：前景、疊在哪個底色上、至少幾比一
struct Pair {
    foreground: &'static str,
    /// 前景之前先疊上去的半透明底色（選取底色等），沒有就直接放在 `ground` 上
    layer: Option<&'static str>,
    ground: &'static str,
    minimum: f64,
}

/// 放得下文字的底色
const SURFACES: [&str; 8] = ["window", "titlebar", "sidebar", "inspector", "statusbar", "card", "message", "popup"];

/// 會出現在程式碼與內文裡的顏色
fn code() -> impl Iterator<Item = &'static str> {
    TOKENS.into_iter().filter(|name| name.starts_with("syntax-")).chain(["inline-code", "link"])
}

/// 側欄、清單與對話裡表示狀態的字、圓點與圖示
fn marks() -> impl Iterator<Item = &'static str> {
    let states = TOKENS.into_iter().filter(|name| name.starts_with("mr-") || name.starts_with("git-"));
    let icons = ["icon", "icon-folder", "icon-repository", "icon-worktree"];
    states.chain(icons).chain(["success", "warning", "danger", "state-running", "state-attention", "state-done"])
}

const fn pair(foreground: &'static str, layer: Option<&'static str>, ground: &'static str, minimum: f64) -> Pair {
    Pair { foreground, layer, ground, minimum }
}

/// 內文 4.5；次要文字、重點色上的字與連結、程式碼、狀態與圖示 3（按鈕與標籤的字是粗體的小字，WCAG 對大字與介面元件的標準是 3）
fn pairs() -> Vec<Pair> {
    let mut all = Vec::new();
    for ground in SURFACES {
        all.push(pair("text", None, ground, 4.5));
        all.push(pair("secondary", None, ground, 3.0));
        all.extend(marks().map(|name| pair(name, None, ground, 3.0)));
    }
    for ground in ["control", "hover"] {
        all.push(pair("text", None, ground, 4.5));
        all.push(pair("secondary", None, ground, 3.0));
    }
    all.extend(["button", "button-hover"].map(|ground| pair("button-text", None, ground, 4.5)));
    for ground in ["window", "sidebar", "inspector", "card"] {
        all.push(pair("selection-text", Some("selection"), ground, 4.5));
        all.push(pair("tab-selected-text", Some("tab-selected"), ground, 4.5));
    }
    all.extend(["accent", "accent-hover", "checkbox"].map(|ground| pair("on-accent", None, ground, 3.0)));
    for ground in ["window", "card", "message", "field", "code-background"] {
        all.extend(code().map(|name| pair(name, None, ground, 3.0)));
    }
    // 檔案樹的圖示照副檔名用語法的顏色
    all.extend(code().map(|name| pair(name, None, "inspector", 3.0)));
    // diff 的底色疊在卡片上，程式碼在上面
    for layer in ["diff-added", "diff-removed"] {
        all.push(pair("text", Some(layer), "card", 4.5));
        all.extend(code().map(|name| pair(name, Some(layer), "card", 3.0)));
    }
    for ground in ["card", "message"] {
        all.push(pair("heading", None, ground, 4.5));
        all.push(pair("quote-text", None, ground, 3.0));
    }
    all.extend(["success", "warning", "danger"].map(|name| pair(name, None, "field", 3.0)));
    all
}

fn mix(top: Rgba, bottom: Rgba) -> Rgba {
    let alpha = u32::from(top[3]);
    let blend = |above: u8, below: u8| {
        let value = (u32::from(above) * alpha + u32::from(below) * (255 - alpha) + 127).div_euclid(255);
        u8::try_from(value).unwrap_or(u8::MAX)
    };
    [blend(top[0], bottom[0]), blend(top[1], bottom[1]), blend(top[2], bottom[2]), 255]
}

fn luminance(color: Rgba) -> f64 {
    let channel = |value: u8| {
        let unit = f64::from(value) / 255.0;
        if unit <= 0.039_28 { unit / 12.92 } else { ((unit + 0.055) / 1.055).powf(2.4) }
    };
    0.0722f64.mul_add(channel(color[2]), 0.2126f64.mul_add(channel(color[0]), 0.7152 * channel(color[1])))
}

#[must_use]
pub fn ratio(first: Rgba, second: Rgba) -> f64 {
    let (a, b) = (luminance(first), luminance(second));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn check(mode: &str, colors: &BTreeMap<String, Rgba>) -> Vec<String> {
    let mut found = Vec::new();
    for one in pairs() {
        let (Some(foreground), Some(ground)) = (colors.get(one.foreground), colors.get(one.ground)) else {
            continue;
        };
        let ground = mix(*ground, [0, 0, 0, 255]);
        let ground = one.layer.and_then(|name| colors.get(name)).map_or(ground, |layer| mix(*layer, ground));
        let seen = ratio(mix(*foreground, ground), ground);
        if seen < one.minimum {
            let on = one.layer.map_or_else(
                || one.ground.to_owned(),
                |layer| trf!("{layer} over {ground}", layer, ground = one.ground),
            );
            found.push(trf!(
                "[{mode}] {foreground} on {on} is only {seen}:1 (at least {minimum}:1)",
                mode,
                foreground = one.foreground,
                on,
                seen = format!("{seen:.1}"),
                minimum = format!("{:.1}", one.minimum)
            ));
        }
    }
    found
}

/// 補完（`Theme::over` 之後）的主題裡對比不夠的搭配；空的就是都過
#[must_use]
pub fn problems(theme: &Theme) -> Vec<String> {
    let mut found = check("dark", &theme.dark);
    found.extend(check("light", &theme.light));
    found
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::path::PathBuf;

    use super::{problems, ratio};
    use crate::Theme;

    #[test]
    fn the_ratio_matches_the_published_extremes() {
        assert!((ratio([0, 0, 0, 255], [255, 255, 255, 255]) - 21.0).abs() < 0.01);
        assert!((ratio([255, 255, 255, 255], [255, 255, 255, 255]) - 1.0).abs() < 0.01);
    }

    #[test]
    fn middle_gray_on_white_is_the_known_ratio() {
        // 0x77 的灰在白底上是 WCAG 常拿來舉例的 4.48:1
        let seen = ratio([0x77, 0x77, 0x77, 255], [255, 255, 255, 255]);
        assert!((seen - 4.48).abs() < 0.02, "{seen}");
        // 深色那一段（<= 0.03928）走線性公式
        assert!(ratio([5, 5, 5, 255], [0, 0, 0, 255]) < 1.2);
    }

    #[test]
    fn the_default_theme_passes() {
        assert_eq!(problems(&Theme::builtin()), Vec::<String>::new());
    }

    /// `AM_THEMES` 指到主題 repo（`agent-management-themes`）的 `plugins/` 時，市集的主題也要過
    #[test]
    fn the_themes_in_the_marketplace_pass() {
        let Some(root) = env::var_os("AM_THEMES").map(PathBuf::from) else {
            return;
        };
        let mut seen = 0;
        for entry in fs::read_dir(root).unwrap() {
            let Ok(text) = fs::read_to_string(entry.unwrap().path().join("theme.toml")) else {
                continue;
            };
            let theme = Theme::parse(&text).unwrap().over(&Theme::builtin());
            assert_eq!(problems(&theme), Vec::<String>::new(), "{}", theme.name);
            seen += 1;
        }
        assert!(seen > 0, "no theme was checked");
    }

    #[test]
    fn a_washed_out_theme_is_reported() {
        let faint = Theme::parse("name = \"f\"\n[dark]\ntext = \"#303030\"").unwrap().over(&Theme::builtin());
        let found = problems(&faint);
        assert!(found.iter().any(|line| line.contains("text on window")), "{found:?}");
    }
}
