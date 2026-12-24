//! 「關於」頁：版本與檔案放在哪裡（跟命令列的 `--version`、`paths` 同一份來源）。

use std::path::Path;

use slint::ComponentHandle as _;

use crate::actions::inspect;
use crate::gui::Gui;
use crate::gui::main::view::{list, short};
use crate::gui::ui::{About, AppWindow, FilePlace};
use am_core::locale::{Msg, msg};
use am_core::problem::Outcome;
use am_core::trf;

/// 列出來的位置（`Local::listing` 的名稱）；其他檔案都在這幾個資料夾裡
const PLACES: [(&str, Msg); 5] = [
    ("config_file", msg("Settings file")),
    ("data", msg("Data")),
    ("state", msg("State and logs")),
    ("cache", msg("Cache")),
    ("worktrees", msg("New worktrees")),
];

pub fn fill(gui: &Gui, window: &AppWindow) {
    let context = gui.context.borrow();
    let listing = context.local.listing();
    let place = |(id, title): (&str, Msg)| {
        let (_, path) = listing.iter().find(|(name, _)| *name == id)?;
        Some(FilePlace {
            title: title.tr().into(),
            path: path.display().to_string().into(),
            label: short(&context, path),
            // 還沒存過東西時沒有那個檔案，Finder 也找不到
            exists: path.exists(),
        })
    };
    let about = window.global::<About<'_>>();
    about.set_version(trf!("Version {version}", version = env!("CARGO_PKG_VERSION")).into());
    about.set_places(list(PLACES.into_iter().filter_map(place).collect()));
}

pub fn reveal(path: &str) -> Outcome {
    inspect::reveal(Path::new(path))
}

#[cfg(test)]
mod tests {
    use slint::{ComponentHandle as _, Model as _};

    use super::PLACES;
    use crate::gui::flow_tests::Stage;
    use crate::gui::settings::show;
    use crate::gui::ui::About;

    #[test]
    fn every_place_is_one_the_command_line_lists() {
        let stage = Stage::new();
        show(&stage.gui, None, Some("about"), None, None);
        let about = stage.window.global::<About<'_>>();
        assert!(about.get_version().ends_with(env!("CARGO_PKG_VERSION")));
        let shown: Vec<_> = about.get_places().iter().collect();
        assert_eq!(shown.len(), PLACES.len());
        // 還沒存過設定：沒有檔案能在 Finder 找
        assert!(!shown[0].exists && shown.iter().all(|one| !one.path.is_empty()));
    }
}
