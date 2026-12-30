//! 設定頁的「逐層」檢視：每個設定在全域與各層父層資料夾疊上去的值（唯讀）。

use std::path::Path;

use slint::{ComponentHandle as _, ModelRc};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, LayerCell, LayerColumn, LayerRow, Settings};
use crate::actions::config;
use crate::model::settings::{SETTINGS, value_name};
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 一格的字：有名稱的選項寫名稱，清單類的值用「、」接，太長的留給畫面切掉
fn text(key: &str, values: &[String]) -> String {
    let shown = values.iter().map(|one| value_name(key, one).map_or(one.as_str(), |name| name.tr()));
    shown.collect::<Vec<_>>().join(tr(", ")).replace('\n', " ")
}

fn name(directory: Option<&Path>) -> String {
    directory.map_or_else(
        || tr("global").to_owned(),
        |one| one.file_name().unwrap_or(one.as_os_str()).to_string_lossy().into_owned(),
    )
}

/// 照目前改的層級重填逐層表
pub fn fill(gui: &Gui, window: &AppWindow) -> Outcome {
    let folder = gui.settings_target.borrow().clone();
    let grid = config::table(&gui.context.borrow(), folder.as_deref())?;
    let settings = window.global::<Settings<'_>>();
    let columns = grid.columns.iter().map(|one| LayerColumn {
        label: name(one.as_deref()).into(),
        path: one.as_ref().map_or_default(|path| path.display().to_string()).into(),
    });
    settings.set_layer_columns(list(columns.collect()));
    let rows = grid.rows.iter().filter_map(|(key, cells)| {
        let setting = SETTINGS.iter().find(|one| one.key == key)?;
        let cells: Vec<LayerCell> =
            cells.iter().map(|cell| LayerCell { text: text(key, &cell.values).into(), own: cell.own }).collect();
        Some(LayerRow {
            label: setting.label.tr().into(),
            section: setting.section.page().into(),
            cells: ModelRc::from(cells.as_slice()),
        })
    });
    settings.set_layer_rows(list(rows.collect()));
    Ok(())
}
