//! 排隊：背景執行中送的訊息先記下來，由執行中的行程在這一輪做完後接著送。

use std::fs;
use std::path::PathBuf;

use super::{Launch, checked_attachments, send_now};
use crate::actions::{Context, snapshot};
use crate::model::session::Mode;
use crate::model::session::Session;
use crate::model::session::claude;
use crate::model::session::queue::{self, Queued};
use crate::model::session::store::PROMPT;
use am_core::problem::{Outcome, Problem};

/// 背景執行中就排隊；閒置但還有排著的（上一輪失敗或被停掉）就接在後面，先送最前面的
pub(super) fn submit(context: &Context, session: &Session, message: Queued) -> Outcome<Launch> {
    let store = &context.store;
    let _lock = queue::lock(&context.store, &session.id)?;
    let mut queue = queue::load(store, &session.id)?;
    let holder = store.holder(&session.id)?.map(|holder| holder.mode);
    if holder == Some(Mode::Headless) {
        queue.push(message);
        queue::save(store, &session.id, &queue)?;
        return Ok(Launch::Queued);
    }
    if queue.is_empty() {
        return send_now(context, session, &message.prompt, &message.attachments);
    }
    // 送出成功才寫回：送不出去時呼叫端會保留這則訊息，寫進佇列的話就重複了
    queue.push(message);
    send_head(context, session, queue)
}

/// 送出最前面的一則；送不出去就留在佇列裡
fn send_head(context: &Context, session: &Session, mut queue: Vec<Queued>) -> Outcome<Launch> {
    if queue.is_empty() {
        return Err(Problem::Refused("沒有排隊中的訊息".to_owned()));
    }
    let head = queue.remove(0);
    let launch = send_now(context, session, &head.prompt, &head.attachments)?;
    queue::save(&context.store, &session.id, &queue)?;
    Ok(launch)
}

/// 閒置時接著送排隊中的訊息
pub fn resume(context: &Context, session: &Session) -> Outcome<Launch> {
    let _lock = queue::lock(&context.store, &session.id)?;
    if context.store.holder(&session.id)?.is_some() {
        return Err(Problem::Refused("這個 session 正在使用中".to_owned()));
    }
    send_head(context, session, queue::load(&context.store, &session.id)?)
}

/// 拿掉第 `position` 則（從 1 起算）
pub fn remove(context: &Context, session: &Session, position: usize) -> Outcome {
    let _lock = queue::lock(&context.store, &session.id)?;
    let mut queue = queue::load(&context.store, &session.id)?;
    let index = position.checked_sub(1).filter(|index| *index < queue.len());
    let index = index.ok_or_else(|| Problem::Refused(format!("佇列裡沒有第 {position} 則")))?;
    queue.remove(index);
    queue::save(&context.store, &session.id, &queue)
}

/// 執行中的行程接下一輪：準備好快照、可讀的資料夾與提示詞。呼叫端持有佇列鎖與 `run.lock`。
/// 回傳 `false` 是沒有下一則
pub(super) fn prepare_next(context: &Context, session: &Session) -> Outcome<bool> {
    let store = &context.store;
    let mut queue = queue::load(store, &session.id)?;
    if queue.is_empty() {
        return Ok(false);
    }
    let next = queue.remove(0);
    let files = checked_attachments(&next.attachments)?;
    let directories: Vec<PathBuf> = files.iter().filter_map(|file| file.parent().map(PathBuf::from)).collect();
    store.set_access(&session.id, &directories)?;
    snapshot::take(context, session, &next.prompt);
    store.clear_outcome(&session.id)?;
    let prompt_file = store.data_directory(&session.id).join(PROMPT);
    fs::write(&prompt_file, claude::with_attachments(&next.prompt, &files))
        .map_err(|error| Problem::io("寫入", &prompt_file, &error))?;
    queue::save(store, &session.id, &queue)?;
    Ok(true)
}
