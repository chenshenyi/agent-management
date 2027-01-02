//! 寫一格：在背景寫進檔案，失敗就回到那一格、留著打好的字。

use std::path::{Path, PathBuf};

use super::super::super::super::super::Gui;
use super::super::super::reload;
use super::super::{Kind, draw, with_sheet};
use super::{HEADER, Place, dirty, find_again, put, settle};
use crate::gui::chrome::said;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_table::{Cell, csv, database};

/// 要寫的一格
struct Write {
    file: PathBuf,
    kind: Kind,
    table: String,
    column: String,
    place: Place,
    value: Option<String>,
    /// 畫面上的舊值；格子不在這一頁時沒有
    old: Option<Cell>,
    version: u64,
    /// 是在復原，不再記一次
    undoing: bool,
}

impl Write {
    /// 回傳 CSV 寫好之後的版本
    fn run(&self) -> Outcome<Option<u64>> {
        let row = match &self.place {
            Place::Header(_) => 0,
            Place::Cell { key, .. } if self.kind == Kind::Database => {
                let (value, old) = (self.value.as_deref(), self.old.as_ref());
                return database::set(&self.file, &self.table, key, &self.column, value, old).map(|()| None);
            }
            Place::Cell { key, .. } => key.parse().unwrap_or(usize::MAX),
        };
        let value = self.value.clone().unwrap_or_default();
        let edit = csv::Edit::Set { row, column: self.place.column(), value };
        csv::edit(&self.file, &edit, Some(self.version)).map(Some)
    }
}

/// 還在看同一個檔案的同一張表
pub(super) fn current(gui: &Gui, file: &Path, table: &str) -> bool {
    gui.inspector.borrow().view.table.as_ref().is_some_and(|one| one.file == file && one.name() == table)
}

/// 沒做成的原因；空的是收掉它
pub fn fail(gui: &Gui, reason: &str) {
    if !reason.is_empty() {
        said::make_way(gui);
    }
    with_sheet(gui, |sheet| sheet.set_problem(reason.into()));
}

/// 寫好了：畫面上先換成新的值，下一次修改才不會被當成別人改過；其他的等重讀
fn wrote(gui: &Gui, write: &Write, version: Option<u64>) {
    let mut state = gui.inspector.borrow_mut();
    let view = &mut state.view;
    let Some(table) = &mut view.table else {
        return;
    };
    if let Some(version) = version {
        table.grid.version = version;
    }
    match &write.place {
        Place::Header(column) => {
            if let Some(one) = table.grid.columns.get_mut(*column) {
                one.name = write.value.clone().unwrap_or_default();
                // 正在照它排：跟著新的名稱
                if view.request.view.sort.as_ref() == Some(&write.column) {
                    view.request.view.sort.clone_from(&write.value);
                }
            }
        }
        Place::Cell { key, column } => {
            let row = table.grid.rows.iter_mut().find(|one| one.key == *key);
            if let Some(one) = row.and_then(|row| row.cells.get_mut(*column)) {
                *one = write.value.clone().map_or(Cell::Null, |text| {
                    if matches!(one, Cell::Number(_)) { Cell::Number(text) } else { Cell::Text(text) }
                });
            }
        }
    }
    // 寫的時候可能已經換了一頁，原本的值照送出時的
    let before = match &write.place {
        Place::Header(_) => Some(Some(write.column.clone())),
        Place::Cell { .. } => write.old.as_ref().map(|old| old.value().map(str::to_owned)),
    };
    view.sheet.undo = before.filter(|_| !write.undoing).map(|value| (write.place.clone(), value));
    view.sheet.seen = None;
}

fn prepare(gui: &Gui, place: Place, value: Option<String>, undoing: bool) -> Option<Write> {
    let state = gui.inspector.borrow();
    let Some(table) = &state.view.table else {
        return None;
    };
    let old = match &place {
        Place::Header(_) => None,
        Place::Cell { key, column } => {
            table.grid.rows.iter().find(|one| one.key == *key).and_then(|row| row.cells.get(*column)).cloned()
        }
    };
    Some(Write {
        file: table.file.clone(),
        kind: table.kind,
        table: table.name().to_owned(),
        column: table.grid.columns.get(place.column()).map_or_default(|one| one.name.clone()),
        place,
        value,
        old,
        version: table.grid.version,
        undoing,
    })
}

/// 在背景寫一格；前一件事還沒做完時回傳 `false`，什麼都沒寫
pub(super) fn store(gui: &Gui, place: Place, value: Option<String>, undoing: bool) -> bool {
    let Some(write) = prepare(gui, place, value, undoing) else {
        return true;
    };
    gui.spawn(tr("Saving…"), move |_| (write.run(), write), |done, (outcome, written)| finish(done, written, outcome))
}

/// 同上，但別的事還在做也照樣寫：要離開這個檔案了，字不會留在畫面上
pub(super) fn store_leaving(gui: &Gui, place: Place, value: String) {
    if let Some(write) = prepare(gui, place, Some(value), false) {
        gui.background(move |_| (write.run(), write), |done, (outcome, written)| finish(done, written, outcome));
    }
}

/// 打的字已經沒有地方放了，跟原因一起說
pub(super) fn lost(text: &str, reason: &str) -> String {
    trf!("Not saved: {text} ({reason})", text, reason)
}

/// 寫完了，或寫不進去
fn finish(done: &Gui, write: Write, outcome: Outcome<Option<u64>>) {
    if !current(done, &write.file, &write.table) {
        if let Err(problem) = outcome {
            done.warn(lost(write.value.as_deref().unwrap_or("NULL"), &problem.to_string()));
        }
        return;
    }
    match outcome {
        Ok(version) => {
            wrote(done, &write, version);
            fail(done, "");
            draw::put(done, false);
        }
        Err(problem) => {
            // 回到那一格，字還在；重讀之後再存一次就是看過新的內容了
            let row = match &write.place {
                Place::Header(_) => Some(HEADER),
                Place::Cell { key, .. } => {
                    let state = done.inspector.borrow();
                    let rows = state.view.table.as_ref().map(|table| &table.grid.rows);
                    rows.and_then(|rows| rows.iter().position(|one| one.key == *key))
                        .and_then(|at| i32::try_from(at).ok())
                }
            };
            let reason = problem.to_string();
            if write.undoing {
                fail(done, &reason);
            } else if let Some(row) = row.filter(|_| !dirty(done)) {
                put(done, write.place, row, write.value.map(Into::into));
                fail(done, &reason);
            } else {
                fail(done, &lost(write.value.as_deref().unwrap_or("NULL"), &reason));
            }
        }
    }
    find_again(done);
    reload(done);
}

pub(super) fn undo(gui: &Gui) {
    if !settle(gui) {
        return;
    }
    let last = gui.inspector.borrow().view.sheet.undo.clone();
    if let Some((place, value)) = last {
        store(gui, place, value, true);
    }
}
