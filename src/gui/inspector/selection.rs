//! 右側欄各個清單選到的列：存在 `State.selected`，畫面上用 `shade` 或 `selected` 欄位上底色。

use slint::{Model as _, ModelRc};

use super::super::Gui;
use super::with_window;
use crate::model::inspect::selection::shade;

/// 各清單選到的東西（路徑相對檔案樹根目錄；commit 是 hash）
#[derive(Debug, Default, Clone)]
pub struct Selected {
    pub file: String,
    pub hit: String,
    pub change: String,
    /// 選到的改動在已暫存那一區
    pub staged: bool,
    pub commit: String,
}

/// 逐列套用 `apply`，只有真的變了才寫回，捲動位置才不會跳掉
fn restyle<T: Clone + PartialEq + 'static>(model: &ModelRc<T>, apply: impl Fn(&mut T)) {
    for index in 0..model.row_count() {
        let Some(mut row) = model.row_data(index) else {
            continue;
        };
        let before = row.clone();
        apply(&mut row);
        if row != before {
            model.set_row_data(index, row);
        }
    }
}

fn layers(row: &str, selected: &str, nested: bool) -> i32 {
    i32::try_from(shade(row, selected, nested)).unwrap_or(i32::MAX)
}

/// 照目前選到的東西重新上底色
pub fn paint(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let selected = gui.inspector.borrow().selected.clone();
        restyle(&inspector.get_files(), |row| row.shade = layers(&row.path, &selected.file, true));
        let tree_results = inspector.get_tree_results();
        restyle(&inspector.get_hits(), |row| row.shade = layers(&row.path, &selected.hit, tree_results));
        let tree_changes = inspector.get_tree_changes();
        restyle(&inspector.get_changes(), |row| {
            let same_area = !row.header && row.staged == selected.staged;
            row.shade = if same_area { layers(&row.path, &selected.change, tree_changes) } else { 0 };
        });
        restyle(&inspector.get_history(), |row| row.selected = row.hash.as_str() == selected.commit);
    });
}

/// 改選到的東西再上底色
pub fn select(gui: &Gui, change: impl FnOnce(&mut Selected)) {
    change(&mut gui.inspector.borrow_mut().selected);
    paint(gui);
}
