//! 選到 session 時的「改動」分頁：每次送出訊息前的快照，與那一回合動到的檔案。
//! 一個回合就是一個 commit，點開、看 diff 都跟 Git 分頁的歷史共用。

use super::history::{file_rows, row};
use crate::actions::snapshot;
use crate::gui::Gui;
use crate::gui::inspector::{Load, load, refresh, with_window};
use crate::gui::main::view::sync;
use crate::gui::ui::CommitRow;
use crate::model::session::Session;

/// 目前選到的 session
fn selected_session(gui: &Gui) -> Option<Session> {
    let selected = gui.selected.borrow().clone();
    let id = selected.strip_prefix("session:")?;
    gui.context.borrow().store.get(id).ok().flatten()
}

/// 選取換了：記下是哪個 session、顯示或隱藏分頁；換了 session 就清掉舊的清單
pub fn follow(gui: &Gui) {
    let id = selected_session(gui).map(|one| one.id);
    let changed = gui.inspector.borrow().session != id;
    with_window(gui, |_, inspector| {
        inspector.set_session(id.is_some());
        if id.is_none() && inspector.get_tab() == 4 {
            inspector.set_tab(0);
        }
    });
    if changed {
        {
            let mut state = gui.inspector.borrow_mut();
            state.session = id;
            state.turns.clear();
        }
        redraw(gui);
        refresh(gui);
    }
}

/// 重讀回合清單（git 要掃工作目錄，放在背景）
pub fn reload(gui: &Gui) {
    let Some(session) = selected_session(gui) else {
        return;
    };
    let context = gui.context.borrow().clone();
    let id = session.id.clone();
    load(
        gui,
        Load::Snapshots,
        move || snapshot::turns(&context, &session),
        move |done, outcome| {
            if done.inspector.borrow().session.as_deref() != Some(id.as_str()) {
                return;
            }
            done.inspector.borrow_mut().turns =
                outcome.unwrap_or_default().into_iter().map(|turn| turn.commit).collect();
            redraw(done);
        },
    );
}

pub fn redraw(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let state = gui.inspector.borrow();
        let mut rows: Vec<CommitRow> = Vec::with_capacity(state.turns.len());
        for turn in &state.turns {
            let open = !turn.hash.is_empty() && state.open_commit.as_deref() == Some(turn.hash.as_str());
            let mut shown = row(turn, open);
            if turn.hash.is_empty() {
                shown.meta = format!("沒有改動 · {}", turn.when).into();
            }
            rows.push(shown);
            if open {
                rows.extend(file_rows(&turn.hash, &state.commit_files, inspector.get_tree_changes()));
            }
        }
        let current = inspector.get_turns();
        if slint::Model::row_count(&current) != rows.len()
            || slint::Model::iter(&current).zip(&rows).any(|(old, new)| old != *new)
        {
            sync(&inspector.get_turns(), rows, PartialEq::eq, |new| inspector.set_turns(new));
        }
    });
}
