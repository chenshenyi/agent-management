//! 改資料庫裡的格子與列：在一個交易裡比對舊的值，而且一定剛好一列。

use std::iter;
use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use rusqlite::types::Value;
use rusqlite::{Row, Transaction, TransactionBehavior, params_from_iter};

use super::super::Cell;
use super::{Shape, cell, column, key, no_table, open, problem, quoted, shape};

/// 反過來；不是 JSON 的當成文字（命令列打 `abc` 就好）
fn key_values(text: &str, count: usize) -> Option<Vec<Value>> {
    let read = serde_json::from_str(text).unwrap_or_else(|_| serde_json::Value::String(text.to_owned()));
    let all = if let serde_json::Value::Array(all) = read { all } else { vec![read] };
    let one = |value: serde_json::Value| match value {
        serde_json::Value::Null => Some(Value::Null),
        serde_json::Value::Number(number) => {
            number.as_i64().map(Value::Integer).or_else(|| number.as_f64().map(Value::Real))
        }
        serde_json::Value::String(word) => Some(Value::Text(word)),
        serde_json::Value::Bool(_) | serde_json::Value::Array(_) | serde_json::Value::Object(_) => None,
    };
    let values: Vec<Value> = all.into_iter().map(one).collect::<Option<_>>()?;
    (values.len() == count).then_some(values)
}

/// 在一個交易裡改一張表；`change` 失敗就全部不算
fn change<T>(
    path: &Path,
    table: &str,
    work: impl FnOnce(&Transaction<'_>, &Shape) -> Result<Outcome<T>, rusqlite::Error>,
) -> Outcome<T> {
    let failed = |error| problem(path, &error);
    let mut connection = open(path, true).map_err(failed)?;
    let shape = shape(&connection, table).map_err(failed)?.ok_or_else(|| no_table(table))?;
    if shape.keys.is_empty() {
        return Err(Problem::Refused(trf!("{table} can only be viewed", table)));
    }
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed)?;
    let done = work(&transaction, &shape).map_err(failed)??;
    transaction.commit().map_err(failed)?;
    Ok(done)
}

/// 認出一列的條件；參數從第 `first` 個開始
fn condition(shape: &Shape, first: usize) -> String {
    let each = shape.keys.iter().enumerate();
    each.map(|(at, name)| format!("{name} IS ?{}", at.saturating_add(first))).collect::<Vec<_>>().join(" AND ")
}

fn no_row(key: &str) -> Problem {
    Problem::Refused(trf!("There is no row {row}", row = key))
}

/// 改一格；`value` 是 `None` 寫成 NULL。文字照欄位宣告的型別變成數字。`seen` 是畫面上的舊值：現在不一樣了就拒絕
///
/// # Errors
///
/// 打不開、沒有那一列或欄位、不能改、值變過了，或資料庫的限制不允許。
pub fn set(path: &Path, table: &str, key: &str, name: &str, value: Option<&str>, seen: Option<&Cell>) -> Outcome {
    let from = quoted(table);
    change(path, table, |transaction, shape| {
        let column = match column(shape, name) {
            Ok(found) if found.editable => quoted(&found.name),
            Ok(_) => {
                return Ok(Err(Problem::Refused(trf!("{column} is computed and cannot be edited", column = name))));
            }
            Err(problem) => return Ok(Err(problem)),
        };
        let Some(keys) = key_values(key, shape.keys.len()) else {
            return Ok(Err(no_row(key)));
        };
        let old: Vec<Value> = transaction
            .prepare(&format!("SELECT {column} FROM {from} WHERE {}", condition(shape, 1)))?
            .query_map(params_from_iter(&keys), |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let [old] = old.as_slice() else {
            return Ok(Err(no_row(key)));
        };
        if seen.is_some_and(|seen| *seen != cell(old.into())) {
            return Ok(Err(Problem::Refused(
                tr("The value was changed by something else; look again before editing").to_owned(),
            )));
        }
        let new = value.map_or(Value::Null, |text| like(old, text));
        let parameters: Vec<Value> = iter::once(new).chain(keys).collect();
        let sql = format!("UPDATE {from} SET {column} = ?1 WHERE {}", condition(shape, 2));
        let changed = transaction.execute(&sql, params_from_iter(parameters))?;
        Ok(if changed == 1 { Ok(()) } else { Err(no_row(key)) })
    })
}

/// 沒有宣告型別的欄位，資料庫不會幫忙轉：原本是數字、新的也讀得成數字就還是數字
fn like(old: &Value, text: &str) -> Value {
    let number = || text.parse().map(Value::Integer).or_else(|_| text.parse().map(Value::Real)).ok();
    match old {
        Value::Integer(_) | Value::Real(_) => number(),
        Value::Null | Value::Text(_) | Value::Blob(_) => None,
    }
    .unwrap_or_else(|| Value::Text(text.to_owned()))
}

/// 新增一列；沒給的欄位用預設值。回傳它的識別
///
/// # Errors
///
/// 打不開、沒有那個欄位，或資料庫的限制不允許。
pub fn add(path: &Path, table: &str, values: &[(String, Option<String>)]) -> Outcome<String> {
    let from = quoted(table);
    change(path, table, |transaction, shape| {
        if let Some(problem) = values.iter().find_map(|(name, _)| column(shape, name).err()) {
            return Ok(Err(problem));
        }
        let names: Vec<String> = values.iter().map(|(name, _)| quoted(name)).collect();
        let marks: Vec<String> = (1..=names.len()).map(|at| format!("?{at}")).collect();
        let rest = if names.is_empty() {
            "DEFAULT VALUES".to_owned()
        } else {
            format!("({}) VALUES ({})", names.join(", "), marks.join(", "))
        };
        let sql = format!("INSERT INTO {from} {rest} RETURNING {}", shape.keys.join(", "));
        let read =
            |row: &Row<'_>| Ok(key((0..shape.keys.len()).map(|at| row.get_ref(at)).collect::<Result<_, _>>()?));
        transaction.query_row(&sql, params_from_iter(values.iter().map(|(_, value)| value)), read).map(Ok)
    })
}

/// 刪掉一列
///
/// # Errors
///
/// 打不開、沒有那一列，或資料庫的限制不允許。
pub fn remove(path: &Path, table: &str, key: &str) -> Outcome {
    let from = quoted(table);
    change(path, table, |transaction, shape| {
        let Some(keys) = key_values(key, shape.keys.len()) else {
            return Ok(Err(no_row(key)));
        };
        let sql = format!("DELETE FROM {from} WHERE {}", condition(shape, 1));
        let changed = transaction.execute(&sql, params_from_iter(keys))?;
        Ok(if changed == 1 { Ok(()) } else { Err(no_row(key)) })
    })
}
