//! 讀好的一頁放上畫面：欄寬照內容算，格子只放得下一行。

use slint::{Model as _, SharedString};

use super::super::super::super::Gui;
use super::super::super::super::main::view::{list, sync};
use super::super::super::super::ui::{Sheet, SheetCell, SheetColumn, SheetRow};
use super::{State, has_source, with_sheet};
use crate::model::plugins::size_text;
use am_core::locale::tr;
use am_core::trf;
use am_table::{Cell, Kind};

/// 畫面上最多幾欄：每一欄都要畫，再多就捲不順；命令列看得到全部
pub(super) const COLUMNS: usize = 200;
/// 一格最多放幾個字，完整的在編輯框
const LETTERS: usize = 200;
/// 一格最窄與最寬
const WIDTHS: (f32, f32) = (64.0, 360.0);

/// 字級 `font-small` 下大約多寬；中日韓的字寬一倍
fn width(text: &str) -> f32 {
    text.chars().take(60).map(|letter| if u32::from(letter) >= 0x1100 { 12.5 } else { 7.0 }).sum()
}

fn one_line(text: &str) -> String {
    let mut line: String = text.chars().take(LETTERS).map(|letter| if letter == '\n' { '⏎' } else { letter }).collect();
    if text.chars().nth(LETTERS).is_some() {
        line.push('…');
    }
    line.replace(['\r', '\t'], " ")
}

fn cell(found: &Cell) -> SheetCell {
    let (text, missing) = match found {
        Cell::Null => ("NULL".to_owned(), true),
        Cell::Number(text) | Cell::Text(text) | Cell::Long(text) => (one_line(text), false),
        Cell::Blob(size) => (trf!("binary · {size}", size = size_text(u64::try_from(*size).unwrap_or(u64::MAX))), true),
    };
    SheetCell { text: text.into(), missing }
}

fn columns(state: &State, rows: &[Vec<SheetCell>]) -> (Vec<SheetColumn>, f32) {
    let view = &state.request.view;
    let mut x = 0.0;
    let mut found = Vec::new();
    for (index, column) in state.grid.columns.iter().take(COLUMNS).enumerate() {
        let sorted = view.sort.is_some() && view.sort == state.sort_name(index);
        // 標題是粗體，右邊還有排序的箭頭
        let widest = rows
            .iter()
            .filter_map(|cells| cells.get(index))
            .map(|one| width(&one.text))
            .fold(width(&column.name).mul_add(1.1, 14.0), f32::max);
        let wide = (widest + 20.0).clamp(WIDTHS.0, WIDTHS.1);
        found.push(SheetColumn {
            name: one_line(&column.name).into(),
            declared: column.declared.as_str().into(),
            x,
            width: wide,
            number: numeric(state, index),
            sorted: i32::from(sorted) + i32::from(sorted && view.descending),
        });
        x += wide;
    }
    (found, x)
}

fn range(state: &State) -> String {
    let grid = &state.grid;
    let rows = if state.kind == Kind::Database && state.tables.is_empty() {
        return tr("This database has no tables").to_owned();
    } else if grid.rows.is_empty() {
        tr("No rows").to_owned()
    } else {
        let (first, last) = (grid.offset.saturating_add(1), grid.offset.saturating_add(grid.rows.len()));
        trf!("{first}–{last} of {total}", first, last, total = grid.total)
    };
    if grid.columns.len() > COLUMNS {
        let all = grid.columns.len();
        format!("{rows} · {}", trf!("first {shown} of {all} columns", shown = COLUMNS, all))
    } else {
        rows
    }
}

/// 這一頁的這一欄都是數字（空的不算）
fn numeric(state: &State, column: usize) -> bool {
    let mut values = state
        .grid
        .rows
        .iter()
        .filter_map(|row| row.cells.get(column)?.value())
        .filter(|one| !one.is_empty())
        .peekable();
    values.peek().is_some() && values.all(|one| one.trim().parse::<f64>().is_ok_and(f64::is_finite))
}

/// `turned` 是換了一批列，要捲回最上面
pub fn put(gui: &Gui, turned: bool) {
    let source = has_source(gui);
    let state = gui.inspector.borrow();
    let Some(table) = &state.view.table else {
        return;
    };
    let grid = &table.grid;
    let cells: Vec<Vec<SheetCell>> =
        grid.rows.iter().map(|row| row.cells.iter().take(COLUMNS).map(cell).collect()).collect();
    let (columns, total) = columns(table, &cells);
    // 識別是一個數字時就用它（CSV 是檔案裡的第幾列，資料庫是主鍵），跟編輯框、確認刪除時寫的一樣
    let named = grid.rows.iter().all(|row| row.key.parse::<i64>().is_ok());
    let position = |index: usize| grid.offset.saturating_add(index).saturating_add(1).to_string();
    let numbers: Vec<String> =
        grid.rows.iter().enumerate().map(|(at, row)| if named { row.key.clone() } else { position(at) }).collect();
    let widest = numbers.iter().map(|one| width(one)).fold(34.0, f32::max) + 18.0;
    let rows = numbers
        .into_iter()
        .zip(cells)
        .map(|(number, cells)| SheetRow { number: number.into(), cells: list(cells) })
        .collect();
    let tables: Vec<SharedString> = table.tables.iter().map(Into::into).collect();
    let picked = table.tables.iter().position(|one| one == table.name());
    let end = grid.offset.saturating_add(grid.rows.len());
    with_sheet(gui, |sheet| {
        sheet.set_kind(match table.kind {
            Kind::Csv => 1,
            Kind::Database => 2,
        });
        sheet.set_has_source(source);
        sheet.set_columns(list(columns));
        sheet.set_width(total);
        sheet.set_number_width(widest);
        sync(&sheet.get_rows(), rows, |_, _| false, |model| sheet.set_rows(model));
        if turned {
            sheet.set_turned(sheet.get_turned().wrapping_add(1));
        }
        sync(&sheet.get_tables(), tables, PartialEq::eq, |model| sheet.set_tables(model));
        sheet.set_table_index(picked.and_then(|one| i32::try_from(one).ok()).unwrap_or(-1));
        sheet.set_range(range(table).into());
        sheet.set_can_back(grid.offset > 0);
        sheet.set_can_next(end < grid.total);
        sheet.set_editable(grid.editable);
        sheet.set_can_undo(state.view.sheet.can_undo());
    });
}

pub fn clear(gui: &Gui) {
    with_sheet(gui, |sheet| {
        sheet.set_kind(0);
        sheet.set_rows(list(Vec::new()));
        sheet.set_columns(list(Vec::new()));
        sheet.set_adding(false);
        sheet.set_row(-1);
        sheet.set_find(SharedString::new());
    });
}

/// 滑鼠在哪一欄；超過最後一欄算最後一欄
pub fn column_at(sheet: &Sheet<'_>, x: f32) -> i32 {
    let columns = sheet.get_columns();
    let found = columns.iter().position(|one| x < one.x + one.width);
    found.or_else(|| columns.row_count().checked_sub(1)).and_then(|one| i32::try_from(one).ok()).unwrap_or(-1)
}
