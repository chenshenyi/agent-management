//! 資料夾的待辦：新增、完成、移除。視窗與命令列都呼叫這裡。

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::Context;
use super::config::main_checkout;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_todo::{Item, Kind};

/// 待辦的鍵是正規化過的路徑，同一個資料夾不會因為寫法不同分成兩份
fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))
}

pub fn list(context: &Context, directory: &Path) -> Outcome<Vec<Item>> {
    Ok(context.todos.load()?.of(&key(directory)?).to_vec())
}

/// 一個資料夾的清單；它是放在別處的 worktree 時，`repository` 是主要 repo 的位置
#[derive(Debug)]
pub struct Listed {
    pub directory: PathBuf,
    pub repository: Option<PathBuf>,
    pub items: Vec<Item>,
}

/// `directory` 與底下每個有待辦的資料夾，連同底下 repo 放在別處的 worktree；已經不在的資料夾不列
pub fn below(context: &Context, directory: &Path) -> Outcome<Vec<Listed>> {
    let base = key(directory)?;
    let listed = context.todos.load()?.lists.into_iter().filter_map(|(folder, items)| {
        let inside = folder.starts_with(&base);
        let repository = if inside { None } else { main_checkout(&folder) };
        let shown = inside || repository.as_ref().is_some_and(|one| one.starts_with(&base));
        (shown && folder.is_dir()).then_some(Listed { directory: folder, repository, items })
    });
    Ok(listed.collect())
}

/// 照 `keys`（`open`、`done`、`kind:<類型>`）篩過的清單，符合項目的上層也留著
pub fn list_filtered<'key>(
    context: &Context,
    directory: &Path,
    keys: impl IntoIterator<Item = &'key str>,
) -> Outcome<Vec<Item>> {
    let view = am_todo::View::parse(keys).map_err(Problem::Refused)?;
    Ok(am_todo::visible(&list(context, directory)?, &view))
}

/// `parent` 是上一層的代號（可以只給開頭），`session` 是記下它的 session（不認得的不記）
pub fn add(
    context: &Context,
    directory: &Path,
    text: &str,
    kind: Kind,
    parent: Option<&str>,
    session: Option<&str>,
) -> Outcome<Item> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Problem::Refused(tr("A to-do cannot be empty").to_owned()));
    }
    let mut item = Item {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        text: text.to_owned(),
        done: false,
        created_at: Timestamp::now().to_string(),
        kind,
        parent: None,
        session: session.and_then(|id| context.store.get(id).ok().flatten()).map(|one| one.id),
    };
    let directory = key(directory)?;
    context.todos.update(|todos| {
        let items = todos.items(&directory);
        if let Some(prefix) = parent {
            item.parent = Some(am_todo::find(items, prefix).map_err(Problem::Refused)?.id.clone());
        }
        items.push(item.clone());
        Ok(())
    })?;
    Ok(item)
}

pub fn set_kind(context: &Context, directory: &Path, id: &str, kind: Kind) -> Outcome {
    let (directory, id) = (key(directory)?, id.to_owned());
    context.todos.update(move |todos| {
        am_todo::find(todos.items(&directory), &id).map_err(Problem::Refused)?.kind = kind;
        Ok(())
    })
}

/// 標成完成或還沒完成；`id` 可以只給開頭
pub fn set_done(context: &Context, directory: &Path, id: &str, done: bool) -> Outcome {
    let (directory, id) = (key(directory)?, id.to_owned());
    context.todos.update(move |todos| {
        let found = am_todo::find(todos.items(&directory), &id).map_err(Problem::Refused)?;
        found.done = done;
        Ok(())
    })
}

pub fn remove(context: &Context, directory: &Path, id: &str) -> Outcome {
    let (directory, id) = (key(directory)?, id.to_owned());
    context.todos.update(move |todos| {
        let items = todos.items(&directory);
        let target = am_todo::find(items, &id).map_err(Problem::Refused)?.id.clone();
        am_todo::remove_where(items, |item| item.id == target);
        Ok(())
    })
}

/// 移除所有已完成的，回傳移除幾項；`deep` 連 [`below`] 列得出來的資料夾一起
pub fn clear_done(context: &Context, directory: &Path, deep: bool) -> Outcome<usize> {
    let folders = if deep {
        below(context, directory)?.into_iter().map(|one| one.directory).collect()
    } else {
        vec![key(directory)?]
    };
    let mut removed: usize = 0;
    context.todos.update(|todos| {
        for folder in &folders {
            removed = removed.saturating_add(am_todo::remove_where(todos.items(folder), |item| item.done));
        }
        Ok(())
    })?;
    Ok(removed)
}
