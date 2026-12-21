//! 主題：把目前主題的顏色填進 `Theme`（`ui/theme.slint`）。深色與淺色各一組，視窗跟著系統切，不必重填。

use std::cell::RefCell;
use std::collections::BTreeMap;

use slint::{Color, ComponentHandle as _};

use super::Gui;
use super::ui::{AppWindow, Colors, Theme as SlintTheme};
use crate::actions::theme;
use am_theme::{Rgba, Theme};

const fn color(found: Rgba) -> Color {
    Color::from_argb_u8(found[3], found[0], found[1], found[2])
}

/// 每個欄位名稱寫一次：對不上 `ui/theme.slint` 的 `Colors` 或 `am_theme::TOKENS` 都過不了編譯或測試
macro_rules! fields {
    ($($field:ident),* $(,)?) => {
        fn fill(colors: &mut Colors, table: &BTreeMap<String, Rgba>) {
            $(
                if let Some(found) = table.get(&stringify!($field).replace('_', "-")) {
                    colors.$field = color(*found);
                }
            )*
        }

        #[cfg(test)]
        const FIELDS: &[&str] = &[$(stringify!($field)),*];
    };
}

fields!(
    window,
    sidebar,
    card,
    card_hover,
    guide,
    control,
    control_hover,
    field,
    border,
    text,
    secondary,
    tertiary,
    input,
    input_border,
    placeholder,
    switch_off,
    brand,
    card_shadow,
    syntax_keyword,
    syntax_text,
    syntax_comment,
    syntax_number,
    syntax_type,
    syntax_function,
    inline_code,
    accent,
    accent_soft,
    on_accent,
    selection,
    selection_text,
    accent_muted,
    link,
    focus,
    warning,
    warning_soft,
    danger,
    danger_soft,
    success,
    success_soft,
    scrim,
    popup_shadow,
    git_modified,
    git_added,
    git_untracked,
    git_deleted,
    git_renamed,
    git_conflict,
    diff_added,
    diff_removed,
    match_background,
);

/// 上次填進去的；一樣就不重填
#[derive(Debug, Default)]
pub struct Applied(RefCell<Option<Theme>>);

pub fn apply(window: &AppWindow, theme: &Theme) {
    let shown = window.global::<SlintTheme<'_>>();
    let mut dark = shown.get_dark_colors();
    let mut light = shown.get_light_colors();
    fill(&mut dark, &theme.dark);
    fill(&mut light, &theme.light);
    shown.set_dark_colors(dark);
    shown.set_light_colors(light);
}

/// 照設定裡選的主題填一次；沒變就什麼都不做。回傳有沒有換
pub fn refresh(gui: &Gui) -> bool {
    let Some(window) = gui.window.upgrade() else {
        return false;
    };
    let theme = theme::current(&gui.context.borrow());
    if gui.theme.0.borrow().as_ref() == Some(&theme) {
        return false;
    }
    apply(&window, &theme);
    gui.theme.0.replace(Some(theme));
    true
}

#[cfg(test)]
mod tests {
    use am_theme::TOKENS;

    use super::FIELDS;

    #[test]
    fn the_screen_and_the_theme_file_use_the_same_names() {
        let mut fields: Vec<String> = FIELDS.iter().map(|one| one.replace('_', "-")).collect();
        let mut tokens: Vec<String> = TOKENS.iter().map(|one| (*one).to_owned()).collect();
        fields.sort();
        tokens.sort();
        assert_eq!(fields, tokens);
    }
}
