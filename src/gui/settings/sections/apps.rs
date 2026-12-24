//! 「資料夾與檔案」頁的「照副檔名指定 App」：`open.files.<副檔名>`，寫進目前改的層級。

use std::path::{Path, PathBuf};

use slint::{ComponentHandle as _, SharedString};

use super::super::{finish, flush, rows, store};
use crate::gui::Gui;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, FileApp, FileApps};
use crate::model::layers::Resolved;
use crate::model::settings::{FILES_PREFIX, change};
use am_core::problem::Problem;

pub fn fill(window: &AppWindow, found: &Resolved, folder: Option<&Path>) {
    let row = |(extension, app): (&String, &String)| FileApp {
        extension: extension.into(),
        app: app.into(),
        // 上層設的在這一層拿不掉
        own: found.origins.get(&format!("{FILES_PREFIX}{extension}")).map(PathBuf::as_path) == folder,
    };
    window.global::<FileApps<'_>>().set_entries(list(found.config.open.files.iter().map(row).collect()));
}

/// 使用者打的副檔名：開檔案時比的是小寫、不含點
fn named(typed: &str) -> String {
    typed.trim().trim_start_matches('.').to_lowercase()
}

/// `app` 是 `None` 代表拿掉
pub fn set(gui: &Gui, window: &AppWindow, typed: &str, app: Option<String>) -> bool {
    // 重填會丟掉這一頁還沒存的，先存起來
    if !flush(gui, window) {
        return false;
    }
    let changed = change(&format!("{FILES_PREFIX}{}", named(typed)), app.map(|one| vec![one]));
    let outcome = changed.map_err(Problem::Refused).and_then(|one| store(gui, &[one]));
    let done = outcome.is_ok();
    finish(gui, window, outcome, "");
    done
}

pub fn pick(gui: &Gui, window: &AppWindow, typed: &str) {
    if let Some(app) = rows::choose_app()
        && set(gui, window, typed, Some(app))
    {
        window.global::<FileApps<'_>>().set_typed(SharedString::new());
    }
}

#[cfg(test)]
mod tests {
    use slint::{ComponentHandle as _, Model as _};

    use super::set;
    use crate::actions::config;
    use crate::gui::flow_tests::Stage;
    use crate::gui::settings::{select, show};
    use crate::gui::ui::{FileApps, Settings};

    #[test]
    fn an_app_is_set_for_the_layer_being_edited() {
        let stage = Stage::new();
        let (gui, window) = (&stage.gui, &stage.window);
        let folder = stage.folder("shop");
        let rows = || {
            let found = window.global::<FileApps<'_>>().get_entries();
            found.iter().map(|one| (one.extension.to_string(), one.app.to_string(), one.own)).collect::<Vec<_>>()
        };
        let entry = |extension: &str, app: &str, own| (extension.to_owned(), app.to_owned(), own);
        show(gui, None, Some("open"), None, None);
        assert!(set(gui, window, " .MD ", Some("Typora".to_owned())));
        assert_eq!(rows(), [entry("md", "Typora", true)]);
        select(gui, Some(folder.clone()));
        // 全域設的在資料夾這一層看得到、拿不掉
        assert_eq!(rows(), [entry("md", "Typora", false)]);
        assert!(set(gui, window, "txt", Some("TextEdit".to_owned())));
        assert_eq!(rows(), [entry("md", "Typora", false), entry("txt", "TextEdit", true)]);
        let context = gui.context.borrow().clone();
        assert_eq!(config::resolved(&context, None).unwrap().config.open.files.len(), 1);
        assert!(set(gui, window, "txt", None));
        assert_eq!(rows(), [entry("md", "Typora", false)]);
        // 不能當副檔名的說明原因，什麼都不寫
        assert!(!set(gui, window, "a/b", Some("X".to_owned())));
        assert!(window.global::<Settings<'_>>().get_message().contains("letters and digits"));
        assert_eq!(rows().len(), 1);
    }
}
