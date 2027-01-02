//! 選到的格子與編輯框：打好的字在去看別的之前先存。

mod cell;
mod rows;

use std::mem;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

pub use self::cell::fail;
use self::cell::{lost, store, store_leaving, undo};
pub use self::rows::{Removal, remove};
use super::super::super::super::Gui;
use super::super::super::super::ui::{AppWindow, Sheet};
use super::super::copy;
use super::draw::COLUMNS;
use super::{Kind, State, with_sheet};
use am_core::locale::tr;
use am_core::trf;
use am_table::Cell;

/// 比這長的用多行的編輯框
const ONE_LINE: usize = 120;
/// 標題列在畫面上的列號
const HEADER: i32 = -2;

/// 一格在檔案裡的位置，跟現在這一頁排在哪裡無關
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Header(usize),
    Cell { key: String, column: usize },
}

impl Place {
    const fn column(&self) -> usize {
        match self {
            Self::Header(column) | Self::Cell { column, .. } => *column,
        }
    }
}

/// 畫面背後的編輯狀態；換檔案就重來
#[derive(Debug, Default)]
pub struct Editing {
    /// 下面這些屬於哪張表；換了表就不算數，列的識別在別的表可能也有
    table: String,
    place: Option<Place>,
    /// 選的時候那一列的內容：CSV 的列只有列號，檔案被別人改過就靠它認；`None` 是剛由自己改的，列號一定對
    seen: Option<Vec<Cell>>,
    /// 上一次改的格子與原本的值
    undo: Option<(Place, Option<String>)>,
    /// 新的一列填了什麼：（第幾欄、名稱、填的字，沒碰過是 `None`）
    adding: Vec<(usize, String, Option<String>)>,
    /// 重讀好之後捲到選到的那一格
    reveal: bool,
}

impl Editing {
    pub const fn can_undo(&self) -> bool {
        self.undo.is_some()
    }
}

/// 有打了還沒存的字
fn dirty(gui: &Gui) -> bool {
    let mut found = false;
    with_sheet(gui, |sheet| {
        found = sheet.get_row() != -1 && sheet.get_locked().is_empty() && sheet.get_draft() != sheet.get_original();
    });
    found
}

/// 正在打字或填新的一列
pub fn busy(gui: &Gui) -> bool {
    dirty(gui) || !gui.inspector.borrow().view.sheet.adding.is_empty()
}

pub fn deselect(gui: &Gui) {
    if !settle(gui) {
        return;
    }
    {
        let editing = &mut gui.inspector.borrow_mut().view.sheet;
        editing.place = None;
        editing.undo = None;
        editing.adding.clear();
    }
    with_sheet(gui, |sheet| {
        sheet.set_row(-1);
        sheet.set_adding(false);
    });
}

/// 不能改的原因；能改是空的
fn locked(state: &State, place: &Place, cell: Option<&Cell>) -> &'static str {
    let computed = state.grid.columns.get(place.column()).is_none_or(|one| !one.editable);
    match cell {
        _ if !state.grid.editable => tr("This table can only be viewed"),
        Some(Cell::Blob(_)) => tr("Binary content cannot be edited here"),
        Some(Cell::Long(_)) => tr("Too long to edit here; this is the beginning"),
        _ if computed => tr("This column is computed"),
        _ => "",
    }
}

/// 把 `place`（這一頁的第 `row` 列）放進編輯框；`draft` 是要留著的字
fn put(gui: &Gui, place: Place, row: i32, draft: Option<SharedString>) {
    let mut state = gui.inspector.borrow_mut();
    let view = &mut state.view;
    let Some(table) = &view.table else {
        return;
    };
    let name = table.grid.columns.get(place.column()).map_or_default(|one| one.name.clone());
    let found = usize::try_from(row).ok().and_then(|row| table.grid.rows.get(row));
    let cell = found.and_then(|one| one.cells.get(place.column()));
    let (value, title) = match &place {
        Place::Header(_) => (name, tr("Column name").to_owned()),
        Place::Cell { key, .. } => {
            let value = cell.and_then(Cell::value).unwrap_or_default().to_owned();
            // 檢視表的列沒有識別
            (value, if key.is_empty() { name } else { trf!("{column} · row {row}", column = name, row = key) })
        }
    };
    let reason = locked(table, &place, cell);
    let null = cell == Some(&Cell::Null);
    let column = i32::try_from(place.column()).unwrap_or(-1);
    view.sheet.seen = found.map(|one| one.cells.clone());
    view.sheet.place = Some(place);
    view.sheet.table = table.name().to_owned();
    drop(state);
    with_sheet(gui, |sheet| {
        let shown = draft.unwrap_or_else(|| value.as_str().into());
        sheet.set_multiline(shown.contains('\n') || shown.chars().nth(ONE_LINE).is_some());
        sheet.set_row(row);
        sheet.set_column(column);
        sheet.set_title(title.into());
        sheet.set_locked(reason.into());
        sheet.set_null(null);
        sheet.set_original(value.into());
        sheet.set_draft(shown);
    });
}

/// 換成另一張表了：原本選的那一格與復原都不算數，沒存成的字寫在訊息裡
fn moved_on(gui: &Gui) -> bool {
    {
        let mut state = gui.inspector.borrow_mut();
        let view = &mut state.view;
        let name = view.table.as_ref().map_or_default(|table| table.name().to_owned());
        if view.sheet.table == name {
            return false;
        }
        view.sheet = Editing { table: name, ..Editing::default() };
    }
    if dirty(gui) {
        let mut reason = String::new();
        with_sheet(gui, |sheet| reason = lost(&sheet.get_draft(), &sheet.get_problem()));
        fail(gui, &reason);
    }
    with_sheet(gui, |sheet| {
        sheet.set_row(-1);
        sheet.set_adding(false);
        sheet.set_can_undo(false);
    });
    true
}

/// 重讀之後找回原本選的那一格；它不在這一頁就不選
pub fn find_again(gui: &Gui) {
    if moved_on(gui) {
        return;
    }
    let (place, row, reveal) = {
        let mut state = gui.inspector.borrow_mut();
        let view = &mut state.view;
        let (Some(place), Some(table)) = (view.sheet.place.take(), &view.table) else {
            return;
        };
        let rows = &table.grid.rows;
        let row = match &place {
            Place::Header(column) => (*column < table.grid.columns.len()).then_some(HEADER),
            Place::Cell { key, column } => {
                let at = rows.iter().position(|one| one.key == *key);
                let seen = view.sheet.seen.as_ref().filter(|_| table.kind == Kind::Csv);
                let same = |row: &usize| seen.is_none_or(|seen| rows.get(*row).is_some_and(|one| one.cells == *seen));
                // 上面多了或少了幾列：照內容找
                let now = at.filter(same).or_else(|| rows.iter().position(|one| Some(&one.cells) == seen));
                now.filter(|_| *column < table.grid.columns.len()).and_then(|found| i32::try_from(found).ok())
            }
        };
        // 照內容找到的，列號不一樣了
        let place = match place {
            Place::Cell { key, column } => {
                let now = row.and_then(|row| usize::try_from(row).ok()).and_then(|row| rows.get(row));
                Place::Cell { key: now.map_or(key, |one| one.key.clone()), column }
            }
            header @ Place::Header(_) => header,
        };
        (place, row, mem::take(&mut view.sheet.reveal))
    };
    let mut draft = None;
    if dirty(gui) {
        with_sheet(gui, |sheet| draft = Some(sheet.get_draft()));
    }
    if let Some(row) = row {
        put(gui, place, row, draft);
        if reveal {
            with_sheet(gui, |sheet| sheet.set_reveal(sheet.get_reveal().wrapping_add(1)));
        }
    } else {
        with_sheet(gui, |sheet| sheet.set_row(-1));
        if let Some(typed) = draft {
            fail(gui, &trf!("That row is no longer here. What you typed: {text}", text = typed));
        }
    }
}

fn selected(gui: &Gui) -> Option<Place> {
    gui.inspector.borrow().view.sheet.place.clone()
}

/// 開始寫就算存過了：之後換頁、換格子不必等它寫完；寫不進去時會連同打的字回到那一格
fn save(gui: &Gui) -> bool {
    let (mut value, mut open) = (SharedString::new(), false);
    with_sheet(gui, |sheet| {
        value = sheet.get_draft();
        open = sheet.get_row() != -1 && sheet.get_locked().is_empty();
    });
    let Some(place) = selected(gui).filter(|_| open) else {
        return true;
    };
    let started = store(gui, place, Some(value.to_string()), false);
    if started {
        with_sheet(gui, |sheet| sheet.set_original(value));
    }
    started
}

/// 打好的字先存起來，才能去看別的；存不了（前一件事還在做）就是 `false`
pub fn settle(gui: &Gui) -> bool {
    !dirty(gui) || save(gui)
}

/// 要換檔案或關掉了
pub fn leave(gui: &Gui) {
    let place = selected(gui).filter(|_| dirty(gui));
    with_sheet(gui, |sheet| {
        if let Some(place) = place {
            store_leaving(gui, place, sheet.get_draft().to_string());
        }
        sheet.set_row(-1);
        sheet.set_adding(false);
    });
}

fn select(gui: &Gui, row: i32, column: i32) {
    let place = {
        let state = gui.inspector.borrow();
        let Some(table) = &state.view.table else {
            return;
        };
        let Some(column) = usize::try_from(column).ok().filter(|one| *one < table.grid.columns.len()) else {
            return;
        };
        if row == HEADER {
            Place::Header(column)
        } else {
            let Some(found) = usize::try_from(row).ok().and_then(|row| table.grid.rows.get(row)) else {
                return;
            };
            Place::Cell { key: found.key.clone(), column }
        }
    };
    if selected(gui).as_ref() == Some(&place) && dirty(gui) {
        return;
    }
    if settle(gui) {
        put(gui, place, row, None);
    }
}

fn shift(gui: &Gui, columns: i32, rows: i32) {
    let (mut row, mut column) = (0, 0);
    with_sheet(gui, |sheet| (row, column) = (sheet.get_row(), sheet.get_column()));
    let last = {
        let state = gui.inspector.borrow();
        let Some(grid) = state.view.table.as_ref().map(|one| &one.grid) else {
            return;
        };
        let last = |count: usize| i32::try_from(count).unwrap_or(i32::MAX).saturating_sub(1).max(0);
        (last(grid.rows.len()), last(grid.columns.len().min(COLUMNS)))
    };
    if row < 0 {
        return select(gui, 0, column.max(0));
    }
    select(gui, row.saturating_add(rows).clamp(0, last.0), column.saturating_add(columns).clamp(0, last.1));
}

fn copy_selected(gui: &Gui) {
    let mut text = String::new();
    with_sheet(gui, |sheet| text = sheet.get_original().to_string());
    if selected(gui).is_some() {
        copy(gui, &text);
    }
}

fn focus_grid(window: &AppWindow) {
    let sheet = window.global::<Sheet<'_>>();
    sheet.set_focus_grid(sheet.get_focus_grid().wrapping_add(1));
}

pub fn bind(sheet: &Sheet<'_>, gui: &Rc<Gui>) {
    on!(gui, sheet, on_select, |target, _shown, row, column| select(&target, row, column));
    on!(gui, sheet, on_move, |target, _shown, columns, rows| shift(&target, columns, rows));
    on!(gui, sheet, on_save, |target, shown| {
        if save(&target) {
            focus_grid(&shown);
        }
    });
    // 按 Enter：沒改過就只是回到表格，不寫，NULL 也不會變成空白
    on!(gui, sheet, on_enter, |target, shown| {
        if settle(&target) {
            focus_grid(&shown);
        }
    });
    on!(gui, sheet, on_revert, |target, shown| {
        let page = shown.global::<Sheet<'_>>();
        page.set_draft(page.get_original());
        fail(&target, "");
        focus_grid(&shown);
    });
    on!(gui, sheet, on_set_null, |target, shown| {
        let page = shown.global::<Sheet<'_>>();
        page.set_draft(page.get_original());
        if let Some(place) = selected(&target) {
            store(&target, place, None, false);
        }
    });
    on!(gui, sheet, on_copy, |target, _shown| copy_selected(&target));
    on!(gui, sheet, on_undo, |target, _shown| undo(&target));
    on!(gui, sheet, on_ask_remove_row, |target, _shown| rows::ask_remove_row(&target));
    on!(gui, sheet, on_ask_remove_column, |target, _shown| rows::ask_remove_column(&target));
    on!(gui, sheet, on_add_column, |target, _shown| rows::add_column(&target));
    on!(gui, sheet, on_start_adding, |target, _shown| rows::start_adding(&target));
    on!(gui, sheet, on_stop_adding, |target, _shown| rows::stop_adding(&target));
    on!(gui, sheet, on_insert, |target, _shown| rows::insert(&target));
    on!(gui, sheet, on_typed, |target, _shown, index, text| {
        let editing = &mut target.inspector.borrow_mut().view.sheet;
        if let Some(field) = usize::try_from(index).ok().and_then(|index| editing.adding.get_mut(index)) {
            field.2 = (!text.is_empty()).then(|| text.to_string());
        }
    });
}
