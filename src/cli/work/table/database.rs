//! `db` 命令。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::show;
use crate::cli::output::Output;
use crate::model::panel::RowView;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_table::database::{add, read, remove, set, tables};

#[derive(Debug, Subcommand)]
pub enum Database {
    /// List the tables and views
    Tables { file: PathBuf },
    /// Show one page of a table
    Show {
        file: PathBuf,
        table: String,
        #[command(flatten)]
        rows: RowView,
    },
    /// Change one cell
    Set {
        file: PathBuf,
        table: String,
        /// The row, as listed in the first column of `show`
        #[arg(allow_negative_numbers = true)]
        row: String,
        column: String,
        #[arg(allow_negative_numbers = true, required_unless_present = "null")]
        value: Option<String>,
        /// Set to NULL
        #[arg(long, conflicts_with = "value")]
        null: bool,
    },
    /// Add a row; columns you leave out get their default
    AddRow {
        file: PathBuf,
        table: String,
        #[arg(value_name = tr("COLUMN=VALUE"), value_parser = pair)]
        values: Vec<(String, String)>,
    },
    /// Delete a row
    RemoveRow {
        file: PathBuf,
        table: String,
        /// The row, as listed in the first column of `show`
        #[arg(allow_negative_numbers = true)]
        row: String,
    },
}

fn pair(text: &str) -> Result<(String, String), String> {
    let found = text.split_once('=').map(|(name, value)| (name.to_owned(), value.to_owned()));
    found.ok_or_else(|| tr("Write it as column=value").to_owned())
}

pub fn run(output: Output, action: Database) -> Outcome {
    let saved = || output.emit(&json!({ "saved": true }), &[tr("Saved").to_owned()]);
    match action {
        Database::Tables { file } => {
            let found = tables(&file)?;
            let all: Vec<Value> = found.iter().map(|one| json!({ "name": one.name, "view": one.view })).collect();
            let lines: Vec<String> = found
                .into_iter()
                .map(|one| if one.view { trf!("{name} (view)", name = one.name) } else { one.name })
                .collect();
            output.emit(&json!(all), &lines);
        }
        Database::Show { file, table, rows } => show(output, &read(&file, &table, &rows.into())?),
        Database::Set { file, table, row, column, value, .. } => {
            set(&file, &table, &row, &column, value.as_deref(), None)?;
            saved();
        }
        Database::AddRow { file, table, values } => {
            let values: Vec<_> = values.into_iter().map(|(name, value)| (name, Some(value))).collect();
            let row = add(&file, &table, &values)?;
            output.emit(&json!({ "row": row }), &[trf!("Added row {row}", row)]);
        }
        Database::RemoveRow { file, table, row } => {
            remove(&file, &table, &row)?;
            saved();
        }
    }
    Ok(())
}
