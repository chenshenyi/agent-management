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

/// 打開別的內容時：只有工作目錄的 diff 有暫存鈕
pub(super) fn opened(gui: &Gui, source: &Source) {
    if let Some(window) = gui.window.upgrade() {
        let page = window.global::<Hunks<'_>>();
        page.set_on(matches!(source, Source::Diff { .. }));
        page.set_staged(matches!(source, Source::Diff { staged: true, .. }));
    }
}

/// 段落標頭只占一列：折到下面的部分接回去，放不下的由畫面在暫存鈕左邊省略
pub(super) fn join_headers(lines: &mut Vec<Line>, colors: &mut Vec<Spans>) {
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        index = index.saturating_add(1);
        if !header(line.kind, &line.text) {
            continue;
        }
        while lines.get(index).is_some_and(|next| next.kind == Kind::Note && !header(next.kind, &next.text)) {
            let rest = lines.remove(index).text;
            if index < colors.len() {
                colors.remove(index);
            }
            if let Some(first) = index.checked_sub(1).and_then(|first| lines.get_mut(first)) {
                first.text.push_str(&rest);
            }
        }
    }
}

fn header(kind: Kind, text: &str) -> bool {
    kind == Kind::Note && text.starts_with("@@ ")
}

/// 在每一段的標頭列記上第幾段（從 1 起）。認出的列數跟 git 給的段數 `count` 不一樣就都不記，免得暫存到別段
pub(super) fn number(rows: &mut [ViewRow], count: usize) {
    let is_header = |row: &&mut ViewRow| row.kind == 3 && row.text.starts_with("@@ ");
    if rows.iter_mut().filter(is_header).count() != count {
        return;
    }
    for (index, row) in rows.iter_mut().filter(is_header).enumerate() {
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
    use super::{Kind, Line, join_headers};

    fn line(kind: Kind, text: &str) -> Line {
        Line { kind, text: text.to_owned(), old: None, new: None }
    }

    #[test]
    fn wrapped_headers_are_joined_back_into_one_row() {
        let mut lines = vec![
            line(Kind::Note, "@@ -2,7 +2,7 @@ export const "),
            line(Kind::Note, "item1 = 1;"),
            line(Kind::Context, "export const item2 = 2;"),
            line(Kind::Note, "@@ -27 +27 @@"),
        ];
        let mut colors = vec![Vec::new(); lines.len()];
        join_headers(&mut lines, &mut colors);
        let texts: Vec<&str> = lines.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(texts, ["@@ -2,7 +2,7 @@ export const item1 = 1;", "export const item2 = 2;", "@@ -27 +27 @@"]);
        assert_eq!(colors.len(), lines.len());
    }
}
