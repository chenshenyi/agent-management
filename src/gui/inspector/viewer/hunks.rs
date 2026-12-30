//! 檔案畫面的「暫存這一段」「取消暫存這一段」。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::super::Gui;
use super::super::super::ui::{AppWindow, Hunks, ViewRow};
use super::super::refresh;
use super::{Source, reload};
use crate::actions::worktree::hunks;
use am_core::locale::tr;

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
