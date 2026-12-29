//! 資料夾的待辦：新增、完成、移除。視窗與命令列都呼叫這裡。

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::Context;
use super::config::main_checkout;
use super::session;
use crate::model::approval::{Approvals, State};
use crate::model::session::Receiver;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_todo::{Change, Item, Kind, Owner, Todos};

/// 待辦的鍵是正規化過的路徑，同一個資料夾不會因為寫法不同分成兩份
fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))
}

pub fn list(context: &Context, directory: &Path) -> Outcome<Vec<Item>> {
    Ok(load(context)?.of(&key(directory)?).to_vec())
}

/// 全部的待辦；等的核可卡片都回答過的，已經不等了
pub fn load(context: &Context) -> Outcome<Todos> {
    let mut all = context.todos.load()?;
    if all.waits_for_cards() {
        let cards = context.approvals.load()?;
        all.release(|id| answered(&cards, id));
    }
    Ok(all)
}

/// 被新的一張取代時看新的那一張；已經從清單拿掉的沒有東西可以等
fn answered(cards: &Approvals, id: &str) -> bool {
    let mut id = id;
    for _ in 0..=cards.items.len() {
        let Some(card) = cards.items.iter().find(|one| one.id == id) else {
            return true;
        };
        match card.replaced_by.as_deref().filter(|_| card.state == State::Replaced) {
            Some(next) => id = next,
            None => return card.state.handled(),
        }
    }
    true
}

/// 認得出核可卡片的代號；`change` 沒寫等什麼就不必讀
fn cards(context: &Context, change: &Change) -> Outcome<Approvals> {
    if change.what.is_some() { context.approvals.load() } else { Ok(Approvals::default()) }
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
    let listed = load(context)?.lists.into_iter().filter_map(|(folder, items)| {
        let inside = folder.starts_with(&base);
        let repository = if inside { None } else { main_checkout(&folder) };
        let shown = inside || repository.as_ref().is_some_and(|one| one.starts_with(&base));
        (shown && folder.is_dir()).then_some(Listed { directory: folder, repository, items })
    });
    Ok(listed.collect())
}

/// 照 `keys`（`open`、`done`、`kind:<類型>`、`waiting:<等誰>`）篩過的清單，符合項目的上層也留著
pub fn list_filtered<'key>(
    context: &Context,
    directory: &Path,
    keys: impl IntoIterator<Item = &'key str>,
) -> Outcome<Vec<Item>> {
    let view = am_todo::View::parse(keys).map_err(Problem::Refused)?;
    Ok(am_todo::visible(&list(context, directory)?, &view))
}

/// 要新增的一項
#[derive(Debug, Default)]
pub struct New<'a> {
    pub text: &'a str,
    pub kind: Kind,
    /// 上一層的代號，可以只給開頭
    pub parent: Option<&'a str>,
    /// 記下它的 session；不認得的不記
    pub session: Option<&'a str>,
    pub change: Change,
}

pub fn add(context: &Context, directory: &Path, new: New<'_>) -> Outcome<Item> {
    let New { text, kind, parent, session, change } = new;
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
        wait: None,
        owner: Owner::Agent,
    };
    let known = cards(context, &change)?;
    change.apply(&mut item, |id| known.items.iter().any(|one| one.id == id)).map_err(Problem::Refused)?;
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

/// 改等誰、等什麼、誰才能做
pub fn set(context: &Context, directory: &Path, id: &str, change: Change) -> Outcome {
    let (directory, id) = (key(directory)?, id.to_owned());
    let known = cards(context, &change)?;
    context.todos.update(move |todos| {
        let found = am_todo::find(todos.items(&directory), &id).map_err(Problem::Refused)?;
        change.apply(found, |card| known.items.iter().any(|one| one.id == card)).map_err(Problem::Refused)
    })
}

/// 記下它的 session 還在，做完了可以跟它說
pub fn has_author(context: &Context, item: &Item) -> bool {
    item.session.as_deref().is_some_and(|id| matches!(context.store.get(id), Ok(Some(_))))
}

/// 使用者做完了：標成完成，並請記下它的 session 接著做。那個 session 不在時，`new_session` 開一個新的。
/// 沒送到就不算完成；回傳給使用者看的一句話
pub fn done_tell(context: &Context, directory: &Path, id: &str, new_session: bool) -> Outcome<String> {
    let folder = key(directory)?;
    let mut items = list(context, &folder)?;
    let item = am_todo::find(&mut items, id).map_err(Problem::Refused)?.clone();
    let author = item.session.as_deref().map(|one| context.store.get(one)).transpose()?.flatten();
    if author.is_none() && !new_session {
        let reason = tr("No session is there to be told; start a new one for it (--new-session), or only mark it done");
        return Err(Problem::Refused(reason.to_owned()));
    }
    // 在鎖裡檢查並先標好：連按兩次也只說一次
    context.todos.update(|todos| {
        let found = am_todo::find(todos.items(&folder), &item.id).map_err(Problem::Refused)?;
        if found.done {
            return Err(Problem::Refused(tr("This to-do is already done").to_owned()));
        }
        found.done = true;
        Ok(())
    })?;
    let text = trf!(
        "The user has done this: {text}\n\nIt is your to-do {id}, now marked as done. Please continue with what was waiting for it.",
        text = item.text,
        id = item.id
    );
    let told = match author {
        Some(author) => session::deliver_to(context, &author, &text),
        None => session::deliver(context, &folder, &item.text, &text, &Receiver::New),
    };
    if told.is_err() {
        set_done(context, &folder, &item.id, false)?;
    }
    told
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
