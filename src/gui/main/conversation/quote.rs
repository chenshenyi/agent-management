//! 檔案檢視的「送到對話框」：查出反白文字在哪個檔案第幾行，在 session 輸入框掛一個標籤，送出時把原文接在訊息後面。

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use crate::gui::Gui;
use crate::gui::main::events::selected_session;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Attach, Inspector, Quote, QuoteTag};
use am_chat::quote;
use am_core::locale::tr;

/// 檔案標頭列的 `ViewRow.kind`
const FILE_ROW: i32 = 4;

/// 第 `row` 列在哪個檔案、第幾行。折行的後半段沒有行號，往上找
fn place(window: &AppWindow, row: usize, directory: &Path) -> (String, Option<String>) {
    let inspector = window.global::<Inspector<'_>>();
    let rows = inspector.get_view_lines();
    let above = || (0..=row).rev().filter_map(|index| rows.row_data(index));
    let line = above().find_map(|one| {
        let number = if one.new.is_empty() { one.old } else { one.new };
        (!number.is_empty()).then(|| number.to_string())
    });
    // 好幾個檔案時看上面最近的標頭；只看一個檔案時是畫面的路徑
    let path = above().find(|one| one.kind == FILE_ROW).map_or_else(
        || {
            let shown = inspector.get_view_path().to_string();
            let relative = Path::new(&shown).strip_prefix(directory);
            relative.map_or_else(|_| shown.clone(), |one| one.to_string_lossy().into_owned())
        },
        |one| one.path.to_string(),
    );
    (path, line)
}

/// 把引用標籤放上畫面
pub fn show(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let tags = gui.quotes.borrow();
    let tags = tags.iter().filter_map(|text| {
        let label = quote::label(text)?.into();
        Some(QuoteTag { label, text: text.trim_end().into() })
    });
    window.global::<Attach<'_>>().set_quotes(list(tags.collect()));
}

/// 訊息後面接上掛著的引用
pub fn with_quotes(gui: &Gui, draft: &str) -> String {
    gui.quotes.borrow().iter().fold(draft.to_owned(), |text, added| quote::append(&text, added))
}

/// 放到目前 session 的輸入框：一段檔案引用掛成標籤，其他文字接在後面。沒選 session 時說明原因
pub fn compose(gui: &Gui, text: &str) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    if selected_session(gui).is_none() {
        return gui.say(tr("Select a session first; there is no input box to put it in"));
    }
    if quote::label(text).is_none() {
        window.invoke_compose(text.into());
        return;
    }
    {
        let mut quotes = gui.quotes.borrow_mut();
        if !quotes.iter().any(|one| one == text) {
            quotes.push(text.to_owned());
        }
    }
    show(gui);
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Quote<'_>>();
    let sending = Rc::clone(gui);
    page.on_send(move |row, line, anchor, cursor| {
        let offset = |value: i32| usize::try_from(value).unwrap_or_default();
        let Some(text) = quote::selected(&line, offset(anchor), offset(cursor)) else {
            return;
        };
        let Some((shown, session)) = sending.window.upgrade().zip(selected_session(&sending)) else {
            return;
        };
        let (path, number) = place(&shown, offset(row), &session.directory);
        compose(&sending, &quote::format(&path, number.as_deref(), text));
    });
    let removing = Rc::clone(gui);
    window.global::<Attach<'_>>().on_remove_quote(move |index| {
        if let Ok(index) = usize::try_from(index) {
            let mut quotes = removing.quotes.borrow_mut();
            if index < quotes.len() {
                quotes.remove(index);
            }
        }
        show(&removing);
    });
    window.global::<Quote<'_>>().on_appended(|draft, added| quote::append(&draft, &added).into());
}
