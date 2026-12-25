//! `csv` 命令。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::json;

use super::show;
use crate::cli::output::Output;
use crate::model::panel::RowView;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_table::csv::{Edit, edit, find_column, read};

#[derive(Debug, Subcommand)]
pub enum Csv {
    /// Show one page as a table; the first line of the file is the header
    Show {
        file: PathBuf,
        #[command(flatten)]
        rows: RowView,
    },
    /// Change one cell (row 0 is the header)
    Set {
        file: PathBuf,
        row: usize,
        /// Name of the column, or its number from 1
        column: String,
        #[arg(allow_negative_numbers = true)]
        value: String,
    },
    /// Add a row; missing values stay empty
    AddRow {
        file: PathBuf,
        #[arg(allow_negative_numbers = true)]
        values: Vec<String>,
        /// Put it after this row (0 is the header); at the end when omitted
        #[arg(long)]
        after: Option<usize>,
    },
    /// Delete a row
    RemoveRow { file: PathBuf, row: usize },
    /// Add an empty column
    AddColumn {
        file: PathBuf,
        name: String,
        /// Put it after this column (name, or number from 1)
        #[arg(long)]
        after: String,
    },
    /// Delete a column with its value in every row
    RemoveColumn {
        file: PathBuf,
        /// Name of the column, or its number from 1
        column: String,
    },
}

pub fn run(output: Output, action: Csv) -> Outcome {
    let (file, change) = match action {
        Csv::Show { file, rows } => {
            show(output, &read(&file, &rows.into())?);
            return Ok(());
        }
        Csv::Set { file, row, column, value } => {
            let column = find_column(&file, &column)?;
            (file, Edit::Set { row, column, value })
        }
        Csv::AddRow { file, values, after } => (file, Edit::AddRow { after, values }),
        Csv::RemoveRow { file, row } => (file, Edit::RemoveRow(row)),
        Csv::AddColumn { file, name, after } => {
            let after = find_column(&file, &after)?;
            (file, Edit::AddColumn { after, name })
        }
        Csv::RemoveColumn { file, column } => {
            let column = find_column(&file, &column)?;
            (file, Edit::RemoveColumn(column))
        }
    };
    edit(&file, &change, None)?;
    output.emit(&json!({ "saved": true }), &[tr("Saved").to_owned()]);
    Ok(())
}
