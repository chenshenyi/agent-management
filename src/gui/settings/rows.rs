//! 設定的列：照 `model::settings` 的表產生，改過的列寫回設定檔。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::main::view::list;
use super::super::ui::{AppWindow, SettingRow, Settings};
use crate::model::layers::Resolved;
use crate::model::settings::{Kind, SETTINGS, change, value_name, values};
use crate::system::config::{Change, Config};
use am_core::locale::{Msg, msg, tr};

const TERMINAL_APP: &str = "terminal.app";
const TERMINALS: [&str; 7] = ["Terminal", "iTerm", "Ghostty", "Warp", "kitty", "Alacritty", "WezTerm"];
/// 可以不設定的下拉選單，代表「沒有值」的那一項
const UNSET: Msg = msg("default");
const KIND_TEXT: i32 = 0;
const KIND_CHOICE: i32 = 1;
const KIND_LIST: i32 = 2;
const KIND_APP: i32 = 3;
const KIND_MULTILINE: i32 = 4;

fn installed_terminals(current: &str, home: &Path) -> Vec<String> {
    let folders =
        [PathBuf::from("/Applications"), PathBuf::from("/System/Applications/Utilities"), home.join("Applications")];
    let installed = |app: &str| folders.iter().any(|folder| folder.join(format!("{app}.app")).is_dir());
    let mut found: Vec<String> = TERMINALS.iter().filter(|app| installed(app)).map(|&app| app.to_owned()).collect();
    if !found.iter().any(|app| app == current) {
        found.push(current.to_owned());
    }
    found
}

fn row(config: &Config, key: &str, home: &Path) -> SettingRow {
    let found = SETTINGS.iter().find(|one| one.key == key);
    let text = values(config, key).join("\n");
    let mut row = SettingRow {
        key: key.into(),
        label: found.map_or_else(String::new, |one| one.label.tr().to_owned()).into(),
        help: found.map_or("", |one| one.help.tr()).into(),
        is_default: values(config, key) == values(&Config::default(), key),
        text: text.as_str().into(),
        loaded: text.as_str().into(),
        ..SettingRow::default()
    };
    let choices: Option<Vec<String>> = match found.map_or(Kind::App, |one| one.kind) {
        // 手改或命令列寫的值不在清單裡也要留著，儲存時才不會被換掉
        Kind::Choice(choices) | Kind::Suggestions(choices) => {
            let mut all: Vec<String> = choices.iter().map(|&one| one.to_owned()).collect();
            if !text.is_empty() && !all.contains(&text) {
                all.push(text.clone());
            }
            // 沒有值要有自己的一項，否則停在第一個選項，一儲存就寫進去
            if text.is_empty() {
                all.insert(0, UNSET.tr().to_owned());
            }
            Some(all)
        }
        // 終端機從裝了的裡面挑
        _ if key == TERMINAL_APP => Some(installed_terminals(&text, home)),
        kind @ (Kind::Text | Kind::List | Kind::App | Kind::Multiline) => {
            row.kind = match kind {
                Kind::List => KIND_LIST,
                Kind::App => KIND_APP,
                Kind::Multiline => KIND_MULTILINE,
                Kind::Text | Kind::Choice(_) | Kind::Suggestions(_) => KIND_TEXT,
            };
            None
        }
    };
    if let Some(choices) = choices {
        row.kind = KIND_CHOICE;
        row.choice = i32::try_from(choices.iter().position(|one| *one == text).unwrap_or_default()).unwrap_or_default();
        // 名稱與代號照同一份清單排，位置才對得上
        let named = |code: &str| value_name(key, code).map(|name| name.tr());
        let shown = |code: &String| named(code).map_or_else(|| code.into(), SharedString::from);
        let note = |code: &String| named(code).map_or_else(SharedString::default, |_| code.into());
        row.names = list(choices.iter().map(shown).collect());
        row.notes = list(choices.iter().map(note).collect());
        row.choices = list(choices.iter().map(SharedString::from).collect());
    }
    row
}

/// 全部設定的列，照定義表的順序；第一列的標記讓畫面知道哪裡不畫分隔線
pub fn all(found: &Resolved, folder: Option<&Path>, home: &Path) -> Vec<SettingRow> {
    let config = &found.config;
    let mut parts = BTreeSet::new();
    let mut plugins = BTreeSet::new();
    let rows = SETTINGS.iter().map(|one| {
        let mut row = row(config, one.key, home);
        row.plugin = one.plugin.into();
        row.part = one.part().into();
        row.first_in_part = parts.insert(one.part());
        row.first_in_plugin = plugins.insert(one.plugin);
        let origin = found.origins.get(one.key);
        row.own = origin.is_some() && origin.map(PathBuf::as_path) == folder;
        row.source = origin
            .map_or_else(
                || if found.global.iter().any(|key| key == one.key) { tr("global") } else { tr("default") }.to_owned(),
                |directory| directory.file_name().unwrap_or(directory.as_os_str()).to_string_lossy().into_owned(),
            )
            .into();
        row
    });
    rows.collect()
}

/// 一列目前的值
fn current(row: &SettingRow) -> Vec<String> {
    let text = if row.kind == KIND_CHOICE {
        let index = usize::try_from(row.choice).unwrap_or_default();
        // 沒有值時第一項是 `UNSET`（見 `row`）。看位置不看字：選項本身也可能就叫 default
        let unset = index == 0 && row.loaded.is_empty();
        row.choices.row_data(index).filter(|_| !unset).unwrap_or_default()
    } else {
        row.text.clone()
    };
    parts(row.kind, &text)
}

/// 一列的文字拆成要寫的值：多行文字整段是一個值，其他一行一個
fn parts(kind: i32, text: &str) -> Vec<String> {
    if kind == KIND_MULTILINE {
        let whole = text.trim_end();
        return if whole.is_empty() { Vec::new() } else { vec![whole.to_owned()] };
    }
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

/// 使用者在這一頁改過的列。沒動過的不寫，別處（命令列）剛改的值才不會被蓋回去
pub fn changes(window: &AppWindow) -> Result<Vec<Change>, String> {
    let settings = window.global::<Settings<'_>>();
    let mut found = Vec::new();
    for row in settings.get_rows().iter() {
        let key = row.key.as_str();
        let new = current(&row);
        if row.reset {
            found.push(change(key, None)?);
        } else if new != parts(row.kind, &row.loaded) {
            found.push(change(key, (!new.is_empty()).then_some(new))?);
        }
    }
    Ok(found)
}

/// 整頁重填之後，把重填前改過、還沒儲存的放回去。比索引不比文字：語系換了，選項的字也換了
pub fn keep_edits(window: &AppWindow, before: &[SettingRow]) {
    for old in before {
        update_row(window, &old.key, |row| {
            if row.loaded == old.loaded && row.choices.row_count() == old.choices.row_count() {
                row.text = old.text.clone();
                row.choice = old.choice;
                row.reset = old.reset;
            }
        });
    }
}

/// 改某一列
fn update_row(window: &AppWindow, key: &str, edit: impl Fn(&mut SettingRow)) {
    let settings = window.global::<Settings<'_>>();
    let model = settings.get_rows();
    for index in 0..model.row_count() {
        if let Some(mut row) = model.row_data(index)
            && row.key == key
        {
            edit(&mut row);
            model.set_row_data(index, row);
        }
    }
}

pub fn reset(window: &AppWindow, key: &str) {
    let default = values(&Config::default(), key);
    update_row(window, key, |row| {
        row.reset = true;
        row.text = default.join("\n").into();
        if row.kind == KIND_CHOICE {
            let found = row.choices.iter().position(|one| default.first().is_some_and(|value| one == value.as_str()));
            row.choice = i32::try_from(found.unwrap_or_default()).unwrap_or_default();
        }
    });
}

/// 使用者選的 App 的路徑
pub fn choose_app() -> Option<String> {
    let dialog = rfd::FileDialog::new().set_directory("/Applications").add_filter("App", &["app"]);
    Some(dialog.pick_file()?.display().to_string())
}

pub fn pick_app(window: &AppWindow, target: &str) {
    let Some(app) = choose_app().map(SharedString::from) else {
        return;
    };
    update_row(window, target, |row| {
        row.text = app.clone();
        row.reset = false;
    });
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use slint::Model as _;

    use super::{current, row};
    use crate::model::settings::{SETTINGS, values};
    use crate::system::config::Config;

    #[test]
    fn an_untouched_row_writes_back_the_same_value() {
        let config = Config::default();
        for setting in SETTINGS {
            let shown = row(&config, setting.key, Path::new("/nonexistent"));
            assert_eq!(current(&shown), values(&config, setting.key), "{}", setting.key);
        }
    }

    #[test]
    fn picking_a_named_option_writes_its_code() {
        let mut shown = row(&Config::default(), "claude.when_denied", Path::new("/nonexistent"));
        for (index, code) in ["ask", "terminal", "notice"].iter().enumerate() {
            shown.choice = i32::try_from(index).unwrap();
            assert_eq!(current(&shown), [*code]);
            assert_eq!(shown.notes.row_data(index).unwrap(), *code);
            assert_ne!(shown.names.row_data(index).unwrap(), *code);
        }
    }
}
