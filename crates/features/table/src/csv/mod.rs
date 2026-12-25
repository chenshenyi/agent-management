//! CSV、TSV。只換掉改到的那一段，其他位元組（BOM、換行、分隔字元、引號）照舊，git 的 diff 只有改的那一格。

mod sheet;
#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;

use am_core::file::replace;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use self::sheet::Sheet;
use super::{Cell, Column, Grid, Row, View};

/// 比這大的不讀
const SIZE_LIMIT: u64 = 50 * 1024 * 1024;

#[must_use]
pub fn is_csv(path: &Path) -> bool {
    path.extension().is_some_and(|one| ["csv", "tsv"].iter().any(|known| one.eq_ignore_ascii_case(known)))
}

/// 要做的修改。列從 1 起算，0 是標題列；欄從 0 起算
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Set {
        row: usize,
        column: usize,
        value: String,
    },
    /// 加在第幾列後面，沒說就是最後；`values` 比欄數少的補空白
    AddRow {
        after: Option<usize>,
        values: Vec<String>,
    },
    RemoveRow(usize),
    /// 加在第幾欄後面
    AddColumn {
        after: usize,
        name: String,
    },
    RemoveColumn(usize),
}

fn version(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn load(path: &Path) -> Outcome<(Sheet, u64)> {
    let failed = |error| Problem::io(tr("read"), path, &error);
    if fs::metadata(path).map_err(failed)?.len() > SIZE_LIMIT {
        return Err(Problem::Refused(tr("The file is too large; open it in an app").to_owned()));
    }
    let bytes = fs::read(path).map_err(failed)?;
    let version = version(&bytes);
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(Problem::Refused(tr("This file is not UTF-8, so it cannot be shown as a table").to_owned()));
    };
    Ok((Sheet::new(path, text), version))
}

/// 兩邊都是數字就照大小，不然照字
fn order(left: &str, right: &str) -> Ordering {
    match (left.trim().parse::<f64>(), right.trim().parse::<f64>()) {
        (Ok(one), Ok(other)) => one.total_cmp(&other),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => left.to_lowercase().cmp(&right.to_lowercase()),
    }
}

/// 第一列當標題
///
/// # Errors
///
/// 讀不到、太大、不是 UTF-8，或沒有要排序的那一欄。
pub fn read(path: &Path, view: &View) -> Outcome<Grid> {
    let (sheet, version) = load(path)?;
    let names = sheet.names();
    let find = view.find.to_lowercase();
    let mut rows: Vec<usize> = (1..sheet.records.len())
        .filter(|&row| {
            let record = sheet.records.get(row);
            find.is_empty()
                || record.is_some_and(|one| {
                    (0..one.len()).any(|column| sheet.value(one, column).to_lowercase().contains(&find))
                })
        })
        .collect();
    if let Some(sort) = &view.sort {
        let column = column(&names, sort)?;
        let value = |row: &usize| sheet.records.get(*row).map_or_default(|one| sheet.value(one, column));
        let mut keyed: Vec<(String, usize)> = rows.iter().map(|row| (value(row), *row)).collect();
        keyed.sort_by(|(one, _), (other, _)| {
            let found = order(one, other);
            if view.descending { found.reverse() } else { found }
        });
        rows = keyed.into_iter().map(|(_, row)| row).collect();
    }
    let shown = rows.iter().skip(view.offset).take(view.limit).filter_map(|&row| {
        let record = sheet.records.get(row)?;
        let cells = (0..names.len()).map(|column| Cell::text(&sheet.value(record, column))).collect();
        Some(Row { key: row.to_string(), cells })
    });
    Ok(Grid {
        rows: shown.collect(),
        total: rows.len(),
        offset: view.offset,
        editable: true,
        version,
        columns: names.into_iter().map(|name| Column { name, declared: String::new(), editable: true }).collect(),
    })
}

/// 欄位的位置：名稱一樣的第一個，不然當成第幾欄（從 1 起算）
fn column(names: &[String], wanted: &str) -> Outcome<usize> {
    let number = || wanted.parse::<usize>().ok()?.checked_sub(1).filter(|&at| at < names.len());
    names
        .iter()
        .position(|one| one == wanted)
        .or_else(number)
        .ok_or_else(|| Problem::Refused(trf!("There is no column {column}", column = wanted)))
}

/// 同 [`column`]，從檔案讀欄位名稱
///
/// # Errors
///
/// 讀不到，或沒有這一欄。
pub fn find_column(path: &Path, wanted: &str) -> Outcome<usize> {
    column(&load(path)?.0.names(), wanted)
}

/// 寫回檔案。`seen` 是畫面上那一份的 [`Grid::version`]：檔案之後被改過就拒絕，免得改到別的列。回傳寫好之後的 [`Grid::version`]
///
/// # Errors
///
/// 讀寫失敗、檔案被改過，或沒有那一列、那一欄。
pub fn edit(path: &Path, edit: &Edit, seen: Option<u64>) -> Outcome<u64> {
    let (sheet, version) = load(path)?;
    if seen.is_some_and(|seen| seen != version) {
        return Err(Problem::Refused(
            tr("The file was changed by something else; look again before editing").to_owned(),
        ));
    }
    let edited = sheet.edited(edit)?;
    replace(path, edited.as_bytes())?;
    Ok(self::version(edited.as_bytes()))
}
