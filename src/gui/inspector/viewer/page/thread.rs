//! 在中間欄看 MR 上的一串留言：照網頁排版，自己寫的可以改；改好放進核可，不直接送出。

use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle as _, SharedString};

use super::super::{Source, current_languages, open, render};
use crate::actions::inspect;
use crate::actions::remark;
use crate::gui::Gui;
use crate::gui::addons::tab;
use crate::gui::highlight::Languages;
use crate::gui::main::conversation::reply::{Links, blocks};
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Draft, NoteRow, Thread as Page};
use am_forge::board::feedback::{Note, visible};
use am_plugin::thread::Thread;

/// 照現在的主題畫一次
pub(in super::super) fn draw(window: &AppWindow, thread: &Thread, languages: &Arc<Languages>) {
    let notes = thread.comment.notes.iter().map(|one| NoteRow {
        id: one.id.as_str().into(),
        author: one.author.as_str().into(),
        mine: one.mine,
        blocks: list(blocks(&visible(&one.body), languages)),
    });
    window.global::<Page<'_>>().set_notes(list(notes.collect()));
}

fn viewing(gui: &Gui) -> Option<Thread> {
    match &gui.inspector.borrow().viewing {
        Some(Source::Thread(thread)) => Some(thread.clone()),
        _ => None,
    }
}

pub fn show(gui: &Gui, thread: Thread) {
    open(gui, Source::Thread(thread), 0);
    render(gui);
}

/// 看別人留在程式碼上的那一整串；`url` 是它的網址
pub(in super::super) fn show_on_line(gui: &Gui, url: &str) {
    let found = {
        let state = gui.inspector.borrow();
        let comment = state.comments.others.iter().find(|one| one.url == url).cloned();
        let request = state.viewing.as_ref().and_then(Source::version).map(|one| one.request.clone());
        comment.zip(request)
    };
    if let Some((comment, request)) = found {
        show(gui, Thread { request, comment });
    }
}

/// 收起輸入區
fn stop(window: &AppWindow) {
    let page = window.global::<Page<'_>>();
    page.set_editing(SharedString::default());
    page.set_draft(SharedString::default());
    window.global::<Draft<'_>>().set_previewing(false);
}

fn find(gui: &Gui, id: &str) -> Option<(Thread, Note)> {
    let thread = viewing(gui)?;
    let note = thread.comment.notes.iter().find(|one| one.id == id)?.clone();
    Some((thread, note))
}

fn save(gui: &Gui, window: &AppWindow, body: &str) {
    let id = window.global::<Page<'_>>().get_editing();
    let target = gui.inspector.borrow().target.clone();
    let Some(((thread, note), target)) = find(gui, &id).zip(target) else {
        return;
    };
    let outcome = remark::edit_note(&gui.context.borrow(), &target, &thread.request, &note, body);
    match outcome {
        Ok(_) => {
            stop(window);
            // 接下來要使用者核可：直接帶過去
            tab::jump(gui, "approval", String::new());
        }
        Err(problem) => gui.say(&problem.to_string()),
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Page<'_>>();
    on!(gui, page, on_edit, |target, shown, id| {
        if let Some((_, note)) = find(&target, &id) {
            shown.global::<Draft<'_>>().set_previewing(false);
            let writing = shown.global::<Page<'_>>();
            writing.set_draft(note.body.into());
            writing.set_editing(id);
        }
    });
    on!(gui, page, on_cancel, |_target, shown| stop(&shown));
    on!(gui, page, on_save, |target, shown, body| save(&target, &shown, &body));
    on!(gui, page, on_open_web, |target, _shown| {
        let url = viewing(&target).map_or_default(|one| one.comment.url);
        if let Err(problem) = inspect::open_url(&url) {
            target.say(&problem.to_string());
        }
    });
    let draft = window.global::<Draft<'_>>();
    on!(gui, draft, on_preview, |target, shown, text| {
        let found = blocks(&text, &current_languages(&target));
        shown.global::<Draft<'_>>().set_blocks(list(found));
    });
    // 留言裡沒有指到本機檔案的連結，只有網頁
    draft.on_open_link(|link| drop(Links::default().target(&link)));
}
