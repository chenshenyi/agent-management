//! 看與改 CSV 檔、`SQLite` 資料庫的命令，跟檔案畫面裡的表格同一組動作。

mod csv;
mod database;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_table::{Cell, Grid};

#[derive(Debug, Subcommand)]
pub enum Table {
    /// CSV and TSV files: show and edit rows, columns and cells (changes are written right away)
    #[command(subcommand)]
    Csv(csv::Csv),
    /// SQLite databases: list tables, show and edit rows (changes are written right away)
    #[command(subcommand)]
    Db(database::Database),
}

impl Table {
    pub const fn owner(&self) -> &'static str {
        match self {
            Self::Csv(_) => "csv",
            Self::Db(_) => "database",
        }
    }
}

pub fn run(output: Output, action: Table) -> Outcome {
    match action {
        Table::Csv(action) => csv::run(output, action),
        Table::Db(action) => database::run(output, action),
    }
}

fn value(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Number(text) => serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
        Cell::Text(text) => json!(text),
        Cell::Long(text) => json!({ "text": text, "truncated": true }),
        Cell::Blob(size) => json!({ "bytes": size }),
    }
}

/// 一格一行：換行與 Tab 會打亂表格
fn line(cell: &Cell) -> String {
    match cell {
        Cell::Null => "NULL".to_owned(),
        Cell::Number(text) | Cell::Text(text) => text.replace('\n', "⏎").replace(['\t', '\r'], " "),
        Cell::Long(text) => format!("{}…", text.replace('\n', "⏎").replace(['\t', '\r'], " ")),
        Cell::Blob(size) => trf!("{size} bytes", size),
    }
}

/// 第一欄是改那一列時用的識別
fn show(output: Output, grid: &Grid) {
    let names: Vec<&str> = grid.columns.iter().map(|one| one.name.as_str()).collect();
    let mut lines = vec![format!("{}\t{}", tr("Row"), names.join("\t"))];
    lines.extend(grid.rows.iter().map(|row| {
        let cells: Vec<String> = row.cells.iter().map(line).collect();
        format!("{}\t{}", row.key, cells.join("\t"))
    }));
    let last = grid.offset.saturating_add(grid.rows.len());
    lines.push(if grid.rows.is_empty() {
        tr("No rows").to_owned()
    } else {
        trf!("{first}–{last} of {total}", first = grid.offset.saturating_add(1), last, total = grid.total)
    });
    let columns: Vec<Value> = grid
        .columns
        .iter()
        .map(|one| json!({ "name": one.name, "type": one.declared, "editable": one.editable }))
        .collect();
    let rows: Vec<Value> = grid
        .rows
        .iter()
        .map(|row| json!({ "row": row.key, "cells": row.cells.iter().map(value).collect::<Vec<_>>() }))
        .collect();
    let found = json!({ "columns": columns, "rows": rows, "total": grid.total, "offset": grid.offset, "editable": grid.editable });
    output.emit(&found, &lines);
}
