//! commit 檢視上「在哪一問的期間做的」那顆標籤：在背景查，不耽誤 diff 出現。

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::super::{Load, load, next, with_window};
use super::super::Source;
use crate::actions::worktree::trace::{self, Made};
use crate::gui::Gui;
use crate::gui::dialogs::jump;
use crate::gui::ui::{AppWindow, CommitTrace};

thread_local! {
    /// 標籤現在指的是哪一段對話
    static SHOWN: RefCell<Option<Made>> = const { RefCell::new(None) };
}

fn put(gui: &Gui, made: Option<Made>) {
    with_window(gui, |window, _| {
        let chip = window.global::<CommitTrace<'_>>();
        chip.set_label(made.as_ref().map_or_else(SharedString::new, |one| one.label().into()));
        chip.set_openable(made.as_ref().is_some_and(|one| one.title.is_some()));
    });
    SHOWN.set(made);
}

/// 換了看的東西：上一個 commit 的標籤與還沒回來的結果都不要了
pub(in crate::gui::inspector::viewer) fn forget(gui: &Gui) {
    next(gui, Load::Trace);
    put(gui, None);
}

/// 內容放上畫面之後：看的是 commit 就查它
pub(in crate::gui::inspector::viewer) fn update(gui: &Gui) {
    let wanted = {
        let state = gui.inspector.borrow();
        let top = state.target.as_ref().and_then(|one| one.top.clone());
        match &state.viewing {
            Some(Source::Commit { hash, .. } | Source::CommitFile { hash, .. }) => top.zip(Some(hash.clone())),
            _ => None,
        }
    };
    let Some((top, hash)) = wanted else {
        return forget(gui);
    };
    // 查的內容在別的執行緒用，設定與 session 清單另外讀一份
    let context = gui.context.borrow().clone();
    load(gui, Load::Trace, move || trace::lookup(&context, &top, &hash), put);
}

pub(in crate::gui::inspector::viewer) fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let opening = Rc::clone(gui);
    window.global::<CommitTrace<'_>>().on_open(move || {
        if let Some(made) = SHOWN.with_borrow(Clone::clone) {
            jump::open_turn(&opening, &made.session, made.turn);
        }
    });
}

#[cfg(test)]
mod tests {
    use slint::{ComponentHandle as _, Model as _};

    use crate::actions::session;
    use crate::actions::worktree::trace;
    use crate::gui::flow_tests::Stage;
    use crate::gui::inspector::show_file;
    use crate::gui::main::events;
    use crate::gui::ui::{CommitTrace, Inspector};

    #[test]
    fn a_blamed_line_leads_to_the_commit_and_on_to_the_conversation() {
        let stage = Stage::new();
        let folder = stage.repository("shop");
        let made = session::create(&stage.gui.context.borrow(), &folder, "talk", "").unwrap();
        trace::remember(&stage.gui.context.borrow(), &folder, "HEAD", &made.id, 1);
        stage.gui.select_now(&format!("dir:{}", folder.display()));
        let page = stage.window.global::<Inspector<'_>>();
        let chip = stage.window.global::<CommitTrace<'_>>();
        show_file(&stage.gui, &folder.join("a.txt"), 0);
        stage.wait("the file", |_| page.get_view_lines().row_count() > 0);
        page.invoke_toggle_blame();
        let first = || page.get_view_lines().row_data(0).map_or_default(|row| row.blame_commit);
        stage.wait("the blame", |_| !first().is_empty());
        page.invoke_open_blame(first());
        stage.wait("the label", |_| !chip.get_label().is_empty());
        assert_eq!(chip.get_label(), "Made during turn 1 of “talk”");
        assert!(chip.get_openable());

        chip.invoke_open();
        stage.wait("the conversation", |stage| {
            events::selected_session(&stage.gui).is_some_and(|one| one.id == made.id)
        });

        // session 移除後字還在，不能點
        session::remove(&stage.gui.context.borrow(), &made).unwrap();
        show_file(&stage.gui, &folder.join("a.txt"), 0);
        assert!(chip.get_label().is_empty(), "換了看的東西就收掉");
    }
}
