//! 右側欄各個清單選到的列：存在 `State.selected`，畫面上用 `shade`（0 或 1）或 `selected` 欄位上底色。

use slint::{Model as _, ModelRc};

use super::super::Gui;
use super::with_window;

/// 各清單選到的東西（路徑相對檔案樹根目錄；commit 是 hash）
#[derive(Debug, Default, Clone)]
pub struct Selected {
    pub file: String,
    pub hit: String,
    pub change: String,
    /// 選到的改動在已暫存那一區
    pub staged: bool,
    pub commit: String,
    /// 選到的是這個 commit 底下的某個檔案（空的是選 commit 本身）
    pub commit_file: String,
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

/// 選到的那一列的底色深度（`Theme.layer` 的層數）；左側欄才有父子層層疊的底色
fn layers(row: &str, selected: &str) -> i32 {
    i32::from(!selected.is_empty() && row == selected) * 2
}

/// 照目前選到的東西重新上底色
pub fn paint(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let selected = gui.inspector.borrow().selected.clone();
        restyle(&inspector.get_files(), |row| row.shade = layers(&row.path, &selected.file));
        restyle(&inspector.get_hits(), |row| row.shade = layers(&row.path, &selected.hit));
        restyle(&inspector.get_changes(), |row| {
            let same_area = !row.header && row.staged == selected.staged;
            row.shade = if same_area { layers(&row.path, &selected.change) } else { 0 };
        });
        for rows in [inspector.get_history(), inspector.get_turns()] {
            restyle(&rows, |row| {
                let in_commit = row.hash.as_str() == selected.commit;
                row.selected = match row.kind {
                    0 => in_commit && selected.commit_file.is_empty(),
                    2 => in_commit && row.path.as_str() == selected.commit_file,
                    _ => false,
                };
            });
        }
    });
}

/// 改選到的東西再上底色
pub fn select(gui: &Gui, change: impl FnOnce(&mut Selected)) {
    change(&mut gui.inspector.borrow_mut().selected);
    paint(gui);
}
