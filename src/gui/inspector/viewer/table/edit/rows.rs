//! 增減列與欄：刪除先問過使用者。

use super::super::super::super::super::Gui;
use super::super::super::super::super::dialogs::{self, Confirm};
use super::super::super::super::super::main::view::list;
use super::super::super::super::super::ui::SheetField;
use super::super::super::reload;
use super::super::draw::COLUMNS;
use super::super::{Kind, State, with_sheet};
use super::cell::{current, fail};
use super::{Place, selected, settle};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_table::{PAGE, csv, database};

/// 確認之後要刪的
#[derive(Debug, Clone)]
pub enum Removal {
    Row(String),
    Column(usize),
}

pub(super) fn start_adding(gui: &Gui) {
    if !settle(gui) {
        return;
    }
    let mut state = gui.inspector.borrow_mut();
    let view = &mut state.view;
    let Some(table) = &view.table else {
        return;
    };
    let open = table.grid.columns.iter().enumerate().take(COLUMNS).filter(|(_, one)| one.editable);
    let fields = open
        .clone()
        .map(|(_, one)| SheetField { name: one.name.as_str().into(), declared: one.declared.as_str().into() });
    let fields = fields.collect();
    view.sheet.adding = open.map(|(at, one)| (at, one.name.clone(), None)).collect();
    drop(state);
    with_sheet(gui, |sheet| {
        sheet.set_fields(list(fields));
        sheet.set_adding(true);
    });
}

pub(super) fn stop_adding(gui: &Gui) {
    gui.inspector.borrow_mut().view.sheet.adding.clear();
    with_sheet(gui, |sheet| sheet.set_adding(false));
}

/// 在背景增減列或欄；`then` 決定重讀之後看哪裡
fn change<T: Send + 'static>(
    gui: &Gui,
    work: impl FnOnce(&State) -> Box<dyn FnOnce() -> Outcome<T> + Send>,
    then: impl FnOnce(&Gui, T) + Send + 'static,
) {
    let (work, file, table) = {
        let state = gui.inspector.borrow();
        let Some(table) = &state.view.table else {
            return;
        };
        (work(table), table.file.clone(), table.name().to_owned())
    };
    gui.spawn(
        tr("Saving…"),
        move |_| work(),
        move |done, outcome| {
            if !current(done, &file, &table) {
                if let Err(problem) = outcome {
                    done.say(&problem.to_string());
                }
                return;
            }
            match outcome {
                Ok(value) => {
                    {
                        // 列號與欄位都可能變了
                        let editing = &mut done.inspector.borrow_mut().view.sheet;
                        editing.undo = None;
                        editing.place = None;
                        editing.seen = None;
                    }
                    with_sheet(done, |sheet| sheet.set_row(-1));
                    fail(done, "");
                    then(done, value);
                }
                Err(problem) => fail(done, &problem.to_string()),
            }
            reload(done);
        },
    );
}

/// 加上填好的那一列：CSV 加在選到的列後面，沒選就在最後
pub(super) fn insert(gui: &Gui) {
    let adding = gui.inspector.borrow().view.sheet.adding.clone();
    let after = match selected(gui) {
        Some(Place::Cell { key, .. }) => key.parse::<usize>().ok(),
        Some(Place::Header(_)) => Some(0),
        None => None,
    };
    let work = |table: &State| -> Box<dyn FnOnce() -> Outcome<(Option<String>, bool)> + Send> {
        let (file, name, version, kind) = (table.file.clone(), table.name().to_owned(), table.grid.version, table.kind);
        let width = table.grid.columns.len();
        let last = table.grid.total.saturating_add(1);
        Box::new(move || match kind {
            Kind::Csv => {
                let mut values = vec![String::new(); width];
                for (at, _, value) in adding {
                    if let Some(slot) = values.get_mut(at) {
                        *slot = value.unwrap_or_default();
                    }
                }
                csv::edit(&file, &csv::Edit::AddRow { after, values }, Some(version))?;
                Ok((Some(after.map_or(last, |row| row.saturating_add(1)).to_string()), after.is_none()))
            }
            Kind::Database => {
                let filled = adding.into_iter().filter_map(|(_, column, value)| value.map(|text| (column, Some(text))));
                let values: Vec<_> = filled.collect();
                database::add(&file, &name, &values).map(|key| (Some(key), true))
            }
        })
    };
    change(gui, work, |done, (key, at_end)| {
        stop_adding(done);
        let mut state = done.inspector.borrow_mut();
        let view = &mut state.view;
        let total = view.table.as_ref().map_or(0, |table| table.grid.total);
        let plain = view.request.view.find.is_empty() && view.request.view.sort.is_none();
        if plain && at_end {
            view.request.view.offset = total.div_euclid(PAGE).saturating_mul(PAGE);
        }
        // 篩選過的清單裡總數不是檔案的列數，不知道它是第幾列
        view.sheet.place = key.filter(|_| plain || !at_end).map(|key| Place::Cell { key, column: 0 });
        view.sheet.reveal = true;
    });
}

fn ask(gui: &Gui, texts: [&str; 2], removal: Removal) {
    if let Some(window) = gui.window.upgrade() {
        let [heading, body] = texts;
        let warning = tr("This cannot be undone");
        dialogs::ask_confirm(gui, &window, [heading, body, warning, tr("Delete")], Confirm::Sheet(removal));
    }
}

pub(super) fn ask_remove_row(gui: &Gui) {
    if let Some(Place::Cell { key, .. }) = selected(gui) {
        let table = gui
            .inspector
            .borrow()
            .view
            .table
            .as_ref()
            .map_or_default(|one| if one.kind == Kind::Database { one.name().to_owned() } else { file_name(one) });
        ask(gui, [tr("Delete this row?"), &trf!("Row {row} of {table}", row = &key, table)], Removal::Row(key));
    }
}

fn file_name(table: &State) -> String {
    table.file.file_name().map_or_default(|name| name.to_string_lossy().into_owned())
}

pub(super) fn ask_remove_column(gui: &Gui) {
    let Some(Place::Header(column)) = selected(gui) else {
        return;
    };
    let text = {
        let state = gui.inspector.borrow();
        let Some(table) = &state.view.table else {
            return;
        };
        let name = table.grid.columns.get(column).map_or_default(|one| one.name.clone());
        trf!("Column {column} of {table}, with its value in every row", column = name, table = file_name(table))
    };
    ask(gui, [tr("Delete this column?"), &text], Removal::Column(column));
}

/// 使用者確認過了
pub fn remove(gui: &Gui, removal: Removal) {
    let work = |table: &State| -> Box<dyn FnOnce() -> Outcome<()> + Send> {
        let (file, name, version, kind) = (table.file.clone(), table.name().to_owned(), table.grid.version, table.kind);
        Box::new(move || {
            let edit = match (removal, kind) {
                (Removal::Row(key), Kind::Database) => return database::remove(&file, &name, &key),
                (Removal::Row(key), Kind::Csv) => csv::Edit::RemoveRow(key.parse().unwrap_or(usize::MAX)),
                (Removal::Column(column), _) => csv::Edit::RemoveColumn(column),
            };
            csv::edit(&file, &edit, Some(version)).map(drop)
        })
    };
    change(gui, work, |_, ()| {});
}

/// 右邊多一欄，名稱馬上可以改
pub(super) fn add_column(gui: &Gui) {
    let Some(after) = selected(gui).map(|one| one.column()) else {
        return;
    };
    let work = |table: &State| -> Box<dyn FnOnce() -> Outcome<()> + Send> {
        let (file, version) = (table.file.clone(), table.grid.version);
        let edit = csv::Edit::AddColumn { after, name: tr("New column").to_owned() };
        Box::new(move || csv::edit(&file, &edit, Some(version)).map(drop))
    };
    change(gui, work, move |done, ()| {
        let editing = &mut done.inspector.borrow_mut().view.sheet;
        editing.place = Some(Place::Header(after.saturating_add(1)));
        editing.reveal = true;
    });
}
