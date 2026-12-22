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
    titlebar,
    sidebar,
    inspector,
    statusbar,
    card,
    card_hover,
    message,
    popup,
    code_background,
    field,
    input,
    hover,
    border,
    separator,
    popup_border,
    input_border,
    guide,
    scrim,
    card_shadow,
    popup_shadow,
    text,
    secondary,
    tertiary,
    placeholder,
    disabled,
    link,
    heading,
    quote_text,
    quote_bar,
    table_border,
    inline_code,
    control,
    control_hover,
    button,
    button_hover,
    button_text,
    checkbox,
    progress,
    progress_track,
    badge,
    accent,
    accent_hover,
    accent_soft,
    accent_muted,
    on_accent,
    focus,
    selection,
    selection_text,
    tab_selected,
    tab_selected_text,
    text_selection,
    tree_highlight,
    drop_target,
    icon,
    icon_folder,
    icon_file,
    icon_repository,
    icon_worktree,
    brand,
    warning,
    danger,
    danger_soft,
    success,
    state_running,
    state_attention,
    state_done,
    state_idle,
    mr_open,
    mr_draft,
    mr_merged,
    mr_closed,
    git_modified,
    git_added,
    git_untracked,
    git_deleted,
    git_renamed,
    git_conflict,
    diff_added,
    diff_removed,
    diff_header,
    line_number,
    line_highlight,
    match_background,
    comment_range,
    syntax_keyword,
    syntax_text,
    syntax_comment,
    syntax_number,
    syntax_boolean,
    syntax_type,
    syntax_namespace,
    syntax_function,
    syntax_macro,
    syntax_attribute,
    syntax_key,
    syntax_link,
    syntax_tag,
    syntax_heading,
    syntax_operator,
    syntax_reference,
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
    use std::fs;
    use std::path::Path;

    use am_theme::TOKENS;

    use super::FIELDS;

    fn read_screens(folder: &Path, into: &mut String) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read_screens(&path, into);
            } else if path.extension().is_some_and(|one| one == "slint") {
                into.push_str(&fs::read_to_string(path).unwrap());
            }
        }
    }

    #[test]
    fn every_color_shows_up_somewhere() {
        let mut screens = String::new();
        read_screens(&Path::new(env!("CARGO_MANIFEST_DIR")).join("ui"), &mut screens);
        let used = |name: &str| {
            let whole = format!("Theme.{name}");
            screens.match_indices(&whole).any(|(at, _)| {
                let next = screens.get(at + whole.len()..).and_then(|rest| rest.chars().next());
                !next.is_some_and(|one| one == '-' || one.is_alphanumeric())
            })
        };
        // 語法上色與行內程式碼的顏色由程式讀（`gui/highlight.rs`）
        let missing: Vec<_> = TOKENS
            .into_iter()
            .filter(|name| !name.starts_with("syntax-") && *name != "inline-code" && !used(name))
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
    }

    #[test]
    fn the_screen_and_the_theme_file_use_the_same_names() {
        let mut fields: Vec<String> = FIELDS.iter().map(|one| one.replace('_', "-")).collect();
        let mut tokens: Vec<String> = TOKENS.iter().map(|one| (*one).to_owned()).collect();
        fields.sort();
        tokens.sort();
        assert_eq!(fields, tokens);
    }
}
