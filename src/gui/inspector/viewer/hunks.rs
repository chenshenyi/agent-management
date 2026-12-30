//! 檔案畫面的「暫存這一段」「取消暫存這一段」。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::super::Gui;
use super::super::super::highlight::Spans;
use super::super::super::ui::{AppWindow, Hunks, ViewRow};
use super::super::refresh;
use super::{Source, reload};
use crate::actions::worktree::hunks;
use am_core::locale::tr;
use am_diff::{Kind, Line};

/// 暫存鈕佔掉的欄數
const BUTTON_COLUMNS: usize = 22;

/// 段落標頭留在一列、讓出右邊給暫存鈕：太長就以「…」結尾，折到下一列的部分拿掉
pub(super) fn shorten(lines: &mut Vec<Line>, colors: &mut Vec<Spans>, columns: usize) {
    let room = columns.saturating_sub(BUTTON_COLUMNS).max(BUTTON_COLUMNS);
    let mut index = 0;
    while let Some(line) = lines.get_mut(index) {
        index = index.saturating_add(1);
        if line.kind != Kind::Note || !line.text.starts_with("@@ ") {
            continue;
        }
        let mut cut = line.text.chars().count() > room;
        while lines.get(index).is_some_and(|next| next.kind == Kind::Note && !next.text.starts_with("@@ ")) {
            lines.remove(index);
            if index < colors.len() {
                colors.remove(index);
            }
            cut = true;
        }
        if cut && let Some(header) = index.checked_sub(1).and_then(|header| lines.get_mut(header)) {
            header.text = header.text.chars().take(room.saturating_sub(1)).chain(['…']).collect();
        }
    }
}

/// 打開別的內容時：只有工作目錄的 diff 有暫存鈕
pub(super) fn opened(gui: &Gui, source: &Source) {
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Hunks<'_>>();
        page.set_on(matches!(source, Source::Diff { .. }));
        page.set_staged(matches!(source, Source::Diff { staged: true, .. }));
    }
}

/// 在每一段的標頭列記上第幾段（從 1 起）
pub(super) fn number(rows: &mut [ViewRow]) {
    let headers = rows.iter_mut().filter(|row| row.kind == 3 && row.text.starts_with("@@ "));
    for (index, row) in headers.enumerate() {
        row.path = index.saturating_add(1).to_string().into();
    }
}

fn apply(gui: &Gui, number: usize) {
    let (viewing, target, seen) = {
        let state = gui.inspector.borrow();
        let seen = number.checked_sub(1).and_then(|index| state.view.hunks.get(index).cloned());
        (state.viewing.clone(), state.target.clone(), seen)
    };
    let (Some(Source::Diff { path, staged }), Some(target), Some(seen)) = (viewing, target, seen) else {
        return;
    };
    let label = if staged { tr("Unstaging") } else { tr("Staging") };
    let work = move |_: &_| hunks::apply(&target, &path, staged, &[number], Some(&[seen]));
    gui.spawn(label, work, |done, outcome| {
        done.say(&outcome.err().map_or_default(|problem| problem.to_string()));
        // 套不上多半是檔案又改了：重讀讓使用者看到現在的樣子
        reload(done);
        refresh(done);
    });
}

pub(super) fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let gui = Rc::clone(gui);
    window.global::<Hunks<'_>>().on_apply(move |number| {
        if let Ok(number) = number.parse() {
            apply(&gui, number);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Kind, Line, shorten};

    fn line(kind: Kind, text: &str) -> Line {
        Line { kind, text: text.to_owned(), old: None, new: None }
    }

    #[test]
    fn long_headers_stay_on_one_row() {
        let mut lines = vec![
            line(Kind::Note, "@@ -2,7 +2,7 @@ export const "),
            line(Kind::Note, "item1 = 1;"),
            line(Kind::Context, "export const item2 = 2;"),
            line(Kind::Note, "@@ -27 +27 @@"),
        ];
        let mut colors = vec![Vec::new(); lines.len()];
        shorten(&mut lines, &mut colors, 46);
        let texts: Vec<&str> = lines.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(texts, ["@@ -2,7 +2,7 @@ export …", "export const item2 = 2;", "@@ -27 +27 @@"]);
        assert_eq!(colors.len(), lines.len());
    }
}
