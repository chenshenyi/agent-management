//! 不等這一輪做完就送排著的某一則：先停掉正在跑的，送出那一則，其他的留在原本的順序。

use std::slice;

use super::{Chosen, carried, hand_over, locate};
use crate::actions::Context;
use crate::actions::session::{Launch, access, checked_attachments, open, send_now, trusted};
use crate::model::session::{Mode, Session};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

/// 馬上送出 `chosen`，正在背景執行的先停掉；沒在執行就直接送。暫停中的佇列照樣暫停，只送這一則。
/// 送不出去時它留在佇列裡；能先看出來的（已經送出、附件不見、開在終端機裡）在停掉之前就拒絕
pub fn interrupt(context: &Context, session: &Session, chosen: &Chosen) -> Outcome<Launch> {
    access::require(context, session)?;
    session.require_directory().map_err(Problem::Refused)?;
    let store = &context.store;
    // 一路持有佇列鎖：正在跑的剛好做完時不會自己接下一則
    let (lock, mut queue) = carried::begin(store, &session.id)?;
    let holder = store.holder(&session.id)?.map(|holder| holder.mode);
    if holder == Some(Mode::Terminal) {
        // `attach` 收尾時也要拿這個鎖，而且那邊正在用
        return Err(Problem::Refused(tr("This session is open in a terminal; end it there first").to_owned()));
    }
    let index = locate(&queue, slice::from_ref(chosen))?.first().copied().unwrap_or_default();
    let message = queue.remove(index);
    checked_attachments(&message.attachments)?;
    if holder.is_some() {
        open::stop(context, session)?;
    }
    if !trusted(context, &session.directory) {
        hand_over(context, session, lock, queue, message)?;
        return Ok(Launch::Untrusted);
    }
    send_now(context, session, &message)?;
    carried::save(store, &session.id, &queue)?;
    Ok(Launch::Background)
}
