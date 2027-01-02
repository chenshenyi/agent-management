//! 分頁的回答要主程式打開的東西：commit、檔案、一串留言，或換到別的分頁。

use std::path::PathBuf;
use std::rc::Weak;

use super::{act_with_input, inside, jump};
use crate::gui::main::events::{self, DIRECTORY_PREFIX};
use crate::gui::{Gui, inspector};
use am_plugin::{Prompt, Response};

/// 讓使用者選檔案，選好了送回同一個功能。對話框接在視窗上、不擋住事件迴圈：這裡還在處理上一個回答
pub(super) fn pick_files(gui: &Gui, name: &str, asked: Prompt) {
    let (later, name) = (Weak::clone(&gui.me), name.to_owned());
    let dialog = rfd::AsyncFileDialog::new().set_title(&asked.title);
    let picking = async move {
        let found = dialog.pick_files().await.unwrap_or_default();
        let paths: Vec<PathBuf> = found.iter().map(|one| one.path().to_path_buf()).collect();
        if let (Some(strong), false, Ok(paths)) = (later.upgrade(), paths.is_empty(), serde_json::to_string(&paths)) {
            act_with_input(&strong, &name, Some(asked.item), asked.action, paths);
        }
    };
    drop(slint::spawn_local(picking));
}

/// `directory` 是分頁現在看的資料夾
pub(super) fn follow(gui: &Gui, directory: Option<PathBuf>, found: Response) {
    if let Some(show) = found.show {
        if show.diff {
            inspector::show_diff(gui, show.path, show.staged);
        } else {
            inspector::show_commit_at(gui, show.commit, show.path, show.version);
        }
    }
    for moved in &found.moved {
        if let Some(base) = directory.as_deref() {
            inspector::follow_moved(gui, base, &moved.from, Some(moved.to.as_str()).filter(|to| !to.is_empty()));
        }
    }
    if let Some(open) = found.open
        && let Some(file) = directory.and_then(|top| inside(&top, &open.path))
    {
        inspector::show_file(gui, &file, open.line);
    }
    if let Some(file) = found.file {
        if file.edit {
            inspector::open_to_edit(gui, file.path);
        } else {
            inspector::show_file(gui, &file.path, 0);
        }
    }
    if let Some(log) = found.log {
        inspector::show_log(gui, log);
    }
    if let Some(thread) = found.thread {
        inspector::show_thread(gui, thread);
    }
    if let Some(next) = found.page {
        // 別的 repo 的：先選到它，頁才會看著它
        if let Some(place) = found.place {
            events::reveal(gui, &format!("{DIRECTORY_PREFIX}{}", place.display()));
        }
        inspector::show_page(gui, &next.tab, next.action);
    }
    if let Some(next) = found.jump {
        jump(gui, &next.tab, next.action);
    }
}
