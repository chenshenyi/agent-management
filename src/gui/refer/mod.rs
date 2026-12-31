//! 把畫面上的東西拖（或從右鍵選單加）進對話：決定加到哪個對話、掛上標籤。內容由 `actions::conversation::refer` 產生。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use crate::actions::conversation::refer::{self, Kind, Reference};
use crate::actions::plugins as market;
use crate::gui::Gui;
use crate::gui::main::conversation::quote;
use crate::gui::main::events::{self, DIRECTORY_PREFIX, selected_session};
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Inspector, MenuEntry, ReferDrag};
use crate::gui::{dialogs, web};
use crate::model::workspace::tree::TERMINAL_PREFIX;
use am_core::locale::tr;
use am_core::trf;
use am_plugin::{Action, Response};

/// 分頁列上「加到對話」的動作代號開頭，後面是引用
const ADD: &str = "app:refer:";
/// 右鍵選單上「加到對話」的代號
pub const MENU: &str = "refer";

/// 加到對話的來源：分頁列給的可能是 extension 的種類
fn dragged(gui: &Gui, source: &str) -> Option<Reference> {
    reference(source).or_else(|| Reference::declared(source, &market::refer_kinds(&gui.context.borrow())))
}

/// 拖曳來源或側欄的列代號指的是什麼
fn reference(source: &str) -> Option<Reference> {
    let folder = |path| Reference::parse(&format!("folder:{path}"));
    source.strip_prefix(DIRECTORY_PREFIX).map_or_else(|| Reference::parse(source), folder)
}

/// 分頁的回答：每一列的引用補成完整的，並在右鍵選單加一項；認不得或不能用的拿掉
pub fn anchor(found: &mut Response, base: &Path, trusted: bool, kinds: &[String]) {
    for row in found.rows.iter_mut().chain(&mut found.lower).chain(&mut found.bottom) {
        let full = Reference::from_row(&row.refer, base, trusted, kinds);
        row.refer = full.map_or_default(|one| one.to_string());
        if !row.refer.is_empty() {
            let add = Action::new(format!("{ADD}{}", row.refer), tr("Add to the conversation"));
            row.menu.push(add.icon("session"));
        }
    }
}

/// 列上的動作是「加到對話」時處理掉，回傳 `true`。只認畫面上某一列自己的引用
pub fn row_action(gui: &Gui, action: &str) -> bool {
    let Some(wanted) = action.strip_prefix(ADD) else {
        return false;
    };
    let Some(window) = gui.window.upgrade() else {
        return true;
    };
    let page = window.global::<Inspector<'_>>();
    let (upper, lower, bottom) = (page.get_external_rows(), page.get_external_lower(), page.get_external_bottom());
    let mut rows = upper.iter().chain(lower.iter()).chain(bottom.iter());
    if let Some(row) = rows.find(|row| row.refer == wanted) {
        add(gui, wanted, &row.text);
    }
    true
}

/// 加到哪裡
enum Target {
    /// 對話的列代號與標題
    Session(String, String),
    /// 沒有對話的資料夾：開 session 的對話框
    Folder(PathBuf),
}

/// 選著的對話或資料夾；選著網頁、終端機時是之前的那一個
fn target(gui: &Gui) -> Option<Target> {
    let selected = gui.selected.borrow().clone();
    let current =
        if reference(&selected).is_some_and(|one| one.kind == Kind::Web) || selected.starts_with(TERMINAL_PREFIX) {
            gui.talked.borrow().clone()
        } else {
            selected
        };
    if let Some(id) = current.strip_prefix("session:") {
        let found = gui.context.borrow().store.get(id).ok().flatten()?;
        return Some(Target::Session(current.clone(), found.title));
    }
    current.strip_prefix(DIRECTORY_PREFIX).map(|path| Target::Folder(PathBuf::from(path)))
}

/// 掛上一個引用：回到對話（或打開開啟 session 的對話框），在背景讀內容
pub fn add(gui: &Gui, source: &str, label: &str) {
    let (Some(window), Some(reference)) = (gui.window.upgrade(), dragged(gui, source)) else {
        return;
    };
    let Some(target) = target(gui) else {
        return gui.say(tr("Select a session or a folder first"));
    };
    events::show_main(gui);
    let directory = match target {
        Target::Session(key, _) => {
            if *gui.selected.borrow() != key {
                gui.select_now(&key);
            }
            selected_session(gui).map(|one| one.directory)
        }
        Target::Folder(path) => {
            if events::selected_directory(gui).ok().as_ref() != Some(&path) {
                gui.select_now(&format!("{DIRECTORY_PREFIX}{}", path.display()));
            }
            dialogs::open_new_session(gui, &window);
            Some(path)
        }
    };
    let Some(directory) = directory else {
        return;
    };
    if !quote::hang(gui, &reference, label) {
        return;
    }
    window.invoke_focus_reply();
    let wanted = reference.clone();
    gui.background(
        move |context| refer::resolve(context, &directory, &wanted),
        move |done, outcome| match outcome {
            Ok(found) => quote::fill(done, &reference, found),
            Err(problem) => {
                quote::take_down(done, &reference);
                done.say(&problem.to_string());
            }
        },
    );
}

/// 側欄那一列的名稱，內容讀到之前寫在標籤上
pub fn label_of(gui: &Gui, key: &str) -> String {
    let lines = gui.last_lines.borrow();
    lines.iter().find(|line| line.item.key() == key).map_or_default(|line| line.label.clone())
}

/// 拖著的時候按 Esc：取消並回傳 `true`
pub fn escape(window: &AppWindow) -> bool {
    let drag = window.global::<ReferDrag<'_>>();
    let dragging = drag.get_active();
    if dragging {
        drag.invoke_cancel();
    }
    dragging
}

/// 放開：在中間區、不是設定頁才算
fn dropped(gui: &Gui, window: &AppWindow) {
    let drag = window.global::<ReferDrag<'_>>();
    let (x, y) = (drag.get_x(), drag.get_y());
    let (left, top) = (window.get_middle_x(), window.get_middle_y());
    let inside = x >= left && x < left + window.get_middle_width() && y >= top && y < top + window.get_middle_height();
    if inside && window.get_page() != 1 {
        add(gui, &drag.get_source(), &drag.get_label());
    }
}

fn started(gui: &Gui, window: &AppWindow) {
    // Esc 要到得了視窗，不能停在網頁裡
    web::place::release_focus(gui);
    let hint = match target(gui) {
        _ if window.get_page() == 1 => String::new(),
        Some(Target::Session(_, title)) => trf!("Release to add to “{title}”", title),
        Some(Target::Folder(_)) => tr("Release to start a session with it").to_owned(),
        None => tr("Select a session or a folder first").to_owned(),
    };
    window.global::<ReferDrag<'_>>().set_hint(hint.into());
}

/// 不碰 App 狀態的部分：右鍵選單的「加到對話」
pub fn install(window: &AppWindow) {
    let drag = window.global::<ReferDrag<'_>>();
    drag.on_offered(|entries, key| {
        let mut all: Vec<MenuEntry> = entries.iter().collect();
        if reference(&key).is_some() {
            let title = tr("Add to the conversation").into();
            let before = all.iter().position(|one| one.danger).unwrap_or(all.len());
            all.insert(before, MenuEntry { id: MENU.into(), title, icon: "session".into(), ..MenuEntry::default() });
        }
        list(all)
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let drag = window.global::<ReferDrag<'_>>();
    on!(gui, drag, on_started, |target, shown| started(&target, &shown));
    on!(gui, drag, on_dropped, |target, shown| dropped(&target, &shown));
}

#[cfg(test)]
mod tests;
