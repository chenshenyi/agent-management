//! 在中間欄看一個背景任務：交代的內容與目前的輸出或回覆，還在跑時定時重讀。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::source::Source;
use super::{fetch, open, render};
use crate::actions::Context;
use crate::actions::conversation::task::look;
use crate::gui::Gui;
use crate::gui::inspector::{PAGE_VIEWER, with_window};
use crate::gui::main::conversation::tasks::PLUGIN;
use crate::gui::main::events::{selected_session, show_main};
use crate::gui::ui::{AppWindow, BackgroundTasks};
use am_core::problem::Outcome;
use am_diff::{Kind, Line, note};

/// 內容之外要顯示的
#[derive(Debug)]
pub(super) struct Shown {
    title: String,
    /// 進行到哪裡
    progress: String,
    running: bool,
}

/// 每一段是一張可以收合的卡片
pub(super) fn read_task(context: &Context, session: &str, id: &str) -> Outcome<(Vec<Line>, Shown)> {
    let found = look(context, session, id)?;
    let line = |kind, text: &str| Line { old: None, new: None, kind, text: text.to_owned() };
    let mut lines = Vec::new();
    for section in found.sections() {
        lines.push(line(Kind::File, section.title));
        lines.extend(section.note.map(note));
        lines.extend(section.text.lines().map(|text| line(Kind::Context, text)));
    }
    let shown = Shown { title: found.trace.description.clone(), progress: found.progress(), running: found.running() };
    Ok((lines, shown))
}

/// 放上讀到的內容；重讀時只動有變的列，捲動位置與收合的段落照舊
pub(super) fn put(gui: &Gui, lines: Vec<Line>, shown: Shown) {
    let changed = {
        let mut state = gui.inspector.borrow_mut();
        state.view.live = shown.running;
        let changed = state.view.lines != lines;
        state.view.lines = lines;
        state.view.colors.clear();
        changed
    };
    with_window(gui, |_, inspector| {
        inspector.set_view_title(shown.title.as_str().into());
        inspector.set_view_path(shown.title.into());
        inspector.set_view_note(shown.progress.into());
    });
    if changed {
        render(gui);
        with_window(gui, |_, inspector| inspector.set_view_loaded(inspector.get_view_loaded().wrapping_add(1)));
    }
}

/// 看選到的 session 的背景任務 `id`
pub fn show(gui: &Gui, id: &str) {
    if let Some(session) = selected_session(gui) {
        open(gui, Source::Task { session: session.id, id: id.to_owned() }, 0);
    }
}

/// 定時：看著的任務還在跑就重讀；上一次還沒讀完不再讀。extension 被移除就關掉這一頁
pub fn follow(gui: &Gui) {
    let shown = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    let task = matches!(gui.inspector.borrow().viewing, Some(Source::Task { .. }));
    if shown && task && !gui.enabled(PLUGIN) {
        return show_main(gui);
    }
    let source = {
        let mut state = gui.inspector.borrow_mut();
        if !shown || !state.view.live {
            return;
        }
        state.view.live = false;
        state.viewing.clone()
    };
    let Some(source @ Source::Task { .. }) = source else {
        return;
    };
    fetch(gui, source, |done, outcome| match outcome {
        Ok(loaded) => super::show_loaded(done, loaded, false),
        // 又開始新的一輪，紀錄換掉了：留著最後看到的內容
        Err(problem) => with_window(done, |_, inspector| inspector.set_view_note(problem.to_string().into())),
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let opened = Rc::clone(gui);
    window.global::<BackgroundTasks<'_>>().on_open(move |id| show(&opened, &id));
}

#[cfg(test)]
mod tests {
    use super::{PLUGIN, follow};
    use crate::gui::flow_tests::Stage;
    use crate::gui::inspector::PAGE_VIEWER;
    use crate::gui::inspector::viewer::Source;

    #[test]
    fn a_task_page_closes_when_the_extension_is_removed() {
        let stage = Stage::new();
        let source = Source::Task { session: "one".to_owned(), id: "b1".to_owned() };
        stage.gui.inspector.borrow_mut().viewing = Some(source);
        stage.window.set_page(PAGE_VIEWER);
        follow(&stage.gui);
        assert_eq!(stage.window.get_page(), PAGE_VIEWER);
        stage.gui.context.borrow_mut().config.plugins.disabled.push(PLUGIN.to_owned());
        follow(&stage.gui);
        assert_eq!(stage.window.get_page(), 0);
    }
}
