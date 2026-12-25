//! `SQLite` 資料庫。看的時候唯讀開檔；改的時候在一個交易裡比對舊的值，而且一定剛好一列。

mod edit;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags, params_from_iter};

pub use self::edit::{add, remove, set};
use super::{Cell, Column, Grid, Row, View};

const HEADER: &[u8] = b"SQLite format 3\0";
/// 別的程式正在寫時等多久
const BUSY: Duration = Duration::from_secs(2);
/// 找或排序一張很大的表最多花多久
const PATIENCE: Duration = Duration::from_secs(15);
/// 每執行幾個虛擬機指令看一次時間
const STEPS: i32 = 10_000;

#[must_use]
pub fn is_database(path: &Path) -> bool {
    let mut start = [0; HEADER.len()];
    path.is_file() && File::open(path).is_ok_and(|mut file| file.read_exact(&mut start).is_ok()) && start == HEADER
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    pub view: bool,
}

/// 一張表怎麼讀、怎麼認出一列
struct Shape {
    columns: Vec<Column>,
    /// 認出一列用的欄位（已加引號）；空的不能改
    keys: Vec<String>,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn problem(path: &Path, error: &rusqlite::Error) -> Problem {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            Problem::Refused(tr("Another program is writing to this database; try again in a moment").to_owned())
        }
        Some(ErrorCode::OperationInterrupted) => {
            Problem::Refused(tr("This took too long, so it was stopped").to_owned())
        }
        // 限制條件不讓改：沒有寫進去
        Some(ErrorCode::ConstraintViolation) => Problem::Refused(error.to_string()),
        _ => Problem::io(tr("open"), path, error),
    }
}

/// WAL 模式而且沒有人開著（旁邊沒有 `-wal`）。照平常唯讀打開會在旁邊留下 `-wal`、`-shm`，看一眼就多出兩個檔
fn resting(path: &Path) -> bool {
    let mut start = [0; 20];
    let wal = File::open(path).is_ok_and(|mut file| file.read_exact(&mut start).is_ok()) && start.ends_with(&[2, 2]);
    // 檔案是連結時，SQLite 把 `-wal` 放在指到的那個檔案旁邊
    let mut beside = path.canonicalize().unwrap_or_else(|_| path.to_owned()).into_os_string();
    beside.push("-wal");
    wal && !Path::new(&beside).exists()
}

/// 當成不會變的檔案打開：不上鎖，也不建任何檔案
fn immutable(path: &Path) -> String {
    let encoded = path.as_os_str().as_bytes().iter().map(|byte| match byte {
        b'/' | b'-' | b'_' | b'.' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => char::from(*byte).to_string(),
        _ => format!("%{byte:02X}"),
    });
    format!("file:{}?immutable=1", encoded.collect::<String>())
}

fn open(path: &Path, write: bool) -> Result<Connection, rusqlite::Error> {
    // 沒有 CREATE：檔案不在就失敗，不會多出一個空的資料庫
    let access = if write { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
    let access = access | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut connection = if !write && resting(path) {
        Connection::open_with_flags(immutable(path), access | OpenFlags::SQLITE_OPEN_URI)?
    } else {
        Connection::open_with_flags(path, access)?
    };
    connection.busy_timeout(BUSY)?;
    // 檔案可能是別人的：結構裡寫的函式不信任，也不能改壞內部的表
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    if write {
        connection.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true)?;
    }
    let started = Instant::now();
    connection.progress_handler(STEPS, Some(move || started.elapsed() > PATIENCE))?;
    Ok(connection)
}

fn list(connection: &Connection) -> Result<Vec<(Table, bool)>, rusqlite::Error> {
    let mut statement = connection.prepare(
        "SELECT name, type FROM pragma_table_list WHERE schema = 'main' AND type <> 'shadow' \
         AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY type = 'view', lower(name)",
    )?;
    let rows = statement.query_map([], |row| {
        let kind: String = row.get(1)?;
        // 虛擬表（全文檢索等）只看不改
        Ok((Table { name: row.get(0)?, view: kind == "view" }, kind == "table"))
    })?;
    rows.collect()
}

fn shape(connection: &Connection, table: &str) -> Result<Option<Shape>, rusqlite::Error> {
    let Some((_, plain)) = list(connection)?.into_iter().find(|(one, _)| one.name == table) else {
        return Ok(None);
    };
    let mut statement = connection
        .prepare("SELECT name, type, pk, hidden FROM pragma_table_xinfo(?1) WHERE hidden <> 1 ORDER BY cid")?;
    let found = statement.query_map([table], |row| {
        let column = Column { name: row.get(0)?, declared: row.get(1)?, editable: plain && row.get::<_, i64>(3)? == 0 };
        Ok((column, row.get::<_, i64>(2)?))
    })?;
    let found: Vec<(Column, i64)> = found.collect::<Result<_, _>>()?;
    let mut primary: Vec<(i64, String)> =
        found.iter().filter(|(_, order)| *order > 0).map(|(one, order)| (*order, quoted(&one.name))).collect();
    primary.sort();
    let mut keys: Vec<String> = primary.into_iter().map(|(_, name)| name).collect();
    if keys.is_empty() {
        // 欄位可能就叫 rowid；三個名稱都被用掉就認不出是哪一列
        let taken = |name: &str| found.iter().any(|(one, _)| one.name.eq_ignore_ascii_case(name));
        keys.extend(["rowid", "_rowid_", "oid"].into_iter().find(|one| !taken(one)).map(str::to_owned));
    }
    if !plain {
        keys.clear();
    }
    Ok(Some(Shape { columns: found.into_iter().map(|(one, _)| one).collect(), keys }))
}

fn cell(value: ValueRef<'_>) -> Cell {
    match value {
        ValueRef::Null => Cell::Null,
        ValueRef::Integer(number) => Cell::Number(number.to_string()),
        // `{:?}`：整數值也寫出 `.0`，看得出是小數
        ValueRef::Real(number) => Cell::Number(format!("{number:?}")),
        ValueRef::Text(bytes) => Cell::text(&String::from_utf8_lossy(bytes)),
        ValueRef::Blob(bytes) => Cell::Blob(bytes.len()),
    }
}

/// 主鍵的值寫成 JSON：一個就是那個值，好幾個是陣列；有二進位的寫不出來，是空的
fn key(values: Vec<ValueRef<'_>>) -> String {
    let one = |value: ValueRef<'_>| {
        Some(match value {
            ValueRef::Null => serde_json::Value::Null,
            ValueRef::Integer(number) => number.into(),
            ValueRef::Real(number) => number.into(),
            ValueRef::Text(bytes) => str::from_utf8(bytes).ok()?.into(),
            ValueRef::Blob(_) => return None,
        })
    };
    let Some(mut all) = values.into_iter().map(one).collect::<Option<Vec<_>>>() else {
        return String::new();
    };
    match all.len() {
        0 => String::new(),
        1 => all.pop().unwrap_or_default().to_string(),
        _ => serde_json::Value::Array(all).to_string(),
    }
}

fn no_table(table: &str) -> Problem {
    Problem::Refused(trf!("There is no table {table}", table))
}

/// 表在前、檢視表在後，各自照名稱
///
/// # Errors
///
/// 打不開，或不是資料庫。
pub fn tables(path: &Path) -> Outcome<Vec<Table>> {
    let read = || Ok(list(&open(path, false)?)?.into_iter().map(|(one, _)| one).collect());
    read().map_err(|error| problem(path, &error))
}

fn page(connection: &Connection, table: &str, shape: Shape, view: &View) -> Result<Grid, rusqlite::Error> {
    let names: Vec<String> = shape.columns.iter().map(|one| quoted(&one.name)).collect();
    let from = quoted(table);
    // `LIKE` 不分大小寫（英文）；要找的字裡的 `%`、`_` 照字面
    let pattern = view.find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let bound: Vec<String> = if view.find.is_empty() { Vec::new() } else { vec![format!("%{pattern}%")] };
    let filter = if bound.is_empty() {
        String::new()
    } else {
        let any: Vec<String> = names.iter().map(|one| format!("{one} LIKE ?1 ESCAPE '\\'")).collect();
        format!(" WHERE {}", any.join(" OR "))
    };
    let mut sorted: Vec<String> = view
        .sort
        .iter()
        .map(|name| format!("{}{}", quoted(name), if view.descending { " DESC" } else { "" }))
        .collect();
    // 值一樣的也要有固定的順序，換頁才不會重複或漏掉
    sorted.extend(shape.keys.iter().cloned());
    let sorted = if sorted.is_empty() { String::new() } else { format!(" ORDER BY {}", sorted.join(", ")) };
    let total: i64 =
        connection
            .query_row(&format!("SELECT count(*) FROM {from}{filter}"), params_from_iter(&bound), |row| row.get(0))?;
    let wanted: Vec<&str> = names.iter().chain(&shape.keys).map(String::as_str).collect();
    let (limit, offset) = (view.limit, view.offset);
    let mut statement = connection
        .prepare(&format!("SELECT {} FROM {from}{filter}{sorted} LIMIT {limit} OFFSET {offset}", wanted.join(", ")))?;
    let rows = statement.query_map(params_from_iter(&bound), |row| {
        let cells = (0..names.len()).map(|at| row.get_ref(at).map(cell)).collect::<Result<_, _>>()?;
        let keys = (names.len()..wanted.len()).map(|at| row.get_ref(at)).collect::<Result<_, _>>()?;
        Ok(Row { key: key(keys), cells })
    })?;
    Ok(Grid {
        rows: rows.collect::<Result<_, _>>()?,
        total: usize::try_from(total).unwrap_or_default(),
        offset,
        editable: !shape.keys.is_empty(),
        version: 0,
        columns: shape.columns,
    })
}

/// 一張表或檢視表的一頁
///
/// # Errors
///
/// 打不開、沒有這張表或要排序的欄位，或花太久。
pub fn read(path: &Path, table: &str, view: &View) -> Outcome<Grid> {
    let failed = |error| problem(path, &error);
    let connection = open(path, false).map_err(failed)?;
    let shape = shape(&connection, table).map_err(failed)?.ok_or_else(|| no_table(table))?;
    if let Some(sort) = &view.sort {
        column(&shape, sort)?;
    }
    page(&connection, table, shape, view).map_err(failed)
}

fn column<'shape>(shape: &'shape Shape, name: &str) -> Outcome<&'shape Column> {
    let found = shape.columns.iter().find(|one| one.name == name);
    found.ok_or_else(|| Problem::Refused(trf!("There is no column {column}", column = name)))
}
