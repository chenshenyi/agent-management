//! 資料夾的待辦：新增、完成、移除。視窗與命令列都呼叫這裡。

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::Context;
use crate::model::todo::{self, Item};
use crate::system::problem::{Outcome, Problem};

/// 待辦的鍵是正規化過的路徑，同一個資料夾不會因為寫法不同分成兩份
fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io("開啟", directory, &error))
}

pub fn list(context: &Context, directory: &Path) -> Outcome<Vec<Item>> {
    Ok(context.todos.load()?.of(&key(directory)?).to_vec())
}

pub fn add(context: &Context, directory: &Path, text: &str) -> Outcome<Item> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Problem::Refused("待辦內容不可以是空的".to_owned()));
    }
    let item = Item {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        text: text.to_owned(),
        done: false,
        created_at: Timestamp::now().to_string(),
    };
    let directory = key(directory)?;
    let added = item.clone();
    context.todos.update(move |todos| {
        todos.items(&directory).push(item);
        Ok(())
    })?;
    Ok(added)
}

/// 標成完成或還沒完成；`id` 可以只給開頭
pub fn set_done(context: &Context, directory: &Path, id: &str, done: bool) -> Outcome {
    let (directory, id) = (key(directory)?, id.to_owned());
    context.todos.update(move |todos| {
        let found = todo::find(todos.items(&directory), &id).map_err(Problem::Refused)?;
        found.done = done;
        Ok(())
    })
}

pub fn remove(context: &Context, directory: &Path, id: &str) -> Outcome {
    let (directory, id) = (key(directory)?, id.to_owned());
    context.todos.update(move |todos| {
        let items = todos.items(&directory);
        let target = todo::find(items, &id).map_err(Problem::Refused)?.id.clone();
        items.retain(|item| item.id != target);
        Ok(())
    })
}

/// 移除所有已完成的，回傳移除幾項
pub fn clear_done(context: &Context, directory: &Path) -> Outcome<usize> {
    let directory = key(directory)?;
    let mut removed = 0;
    context.todos.update(|todos| {
        let items = todos.items(&directory);
        let before = items.len();
        items.retain(|item| !item.done);
        removed = before - items.len();
        Ok(())
    })?;
    Ok(removed)
}
